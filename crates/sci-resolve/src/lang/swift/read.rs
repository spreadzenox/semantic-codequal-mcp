//! One Swift file: its types, its functions, its calls, and every value on which
//! a call is made, in the words of [`super::form`].
use super::form::*;
use crate::unit::{self, CallSite, ClassDecl, FnDecl, Name, Owner, ParamDecl, Receiver, Unit};
use sci_uast::{flag, Kind, NodeId, Op, Role, Tree, NONE};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Bind {
    Var(u32),
    Function(u32),
}

struct Reader<'t> {
    tree: &'t Tree,
    source: &'t str,
    unit: Unit,
    file: File,
    frames: Vec<Vec<(Name, Bind)>>,
    scope: u32,
    /// Type whose body is being read, and function.
    class: Option<u32>,
    function: Option<u32>,
    /// Type parameters in reach, and the names that no other ones have.
    params: Vec<(Name, Name)>,
    /// Two files may open on `struct A<T>` and `extension A where T: P`: their `T` are not one.
    mark: u32,
    parents: Vec<NodeId>,
}

pub fn read(tree: &Tree, source: &str, path: &str, library: bool) -> Unit {
    let mut r = Reader {
        tree,
        source,
        unit: Unit::new(tree.lang, path, "", library),
        file: File { module: super::module_of(path, library).into(), ..File::default() },
        frames: vec![Vec::new()],
        scope: 0,
        class: None,
        function: None,
        params: Vec::new(),
        mark: path.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193)),
        parents: tree.parents(),
    };
    r.file.scopes.push(Scope { place: Place::File, up: NOWHERE, near: Vec::new() });
    r.unit.uses.push("Swift".into());
    for id in tree.children(0) {
        r.value(id, &Want::No);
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
        let end = self.rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(self.rest.len());
        let word;
        (word, self.rest) = self.rest.split_at(end);
        word
    }

    /// Words that only qualify the type behind them.
    fn skip(&mut self, words: &[&str]) {
        loop {
            let (before, word) = (self.rest, self.word());
            let more = self.rest.trim_start().starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '(' | '['));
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

/// A type of the standard library.
fn plain(name: &str, args: Vec<Type>) -> Type {
    Type::Named(0, vec![(name.into(), args.into())].into())
}

impl Reader<'_> {
    fn finish(mut self) -> Unit {
        for module in &self.file.imports {
            self.unit.uses.push(module.clone());
            self.unit.stars.push(module.clone());
        }
        for (i, class) in self.unit.classes.iter_mut().enumerate() {
            let form = &self.file.classes[i];
            let around = class.outer.is_none() && class.op != Op::Impl && form.scope != NOWHERE;
            if around && !class.name.is_empty() {
                self.unit.exports.push((class.name.clone(), unit::Ex::Class(i as u32)));
            }
            let named = form.bases.iter().filter_map(|b| match b {
                Type::Named(_, parts) => parts.last().map(|p| unit::Ex::Name(p.0.clone())),
                _ => None,
            });
            class.bases = named.collect();
        }
        for (i, f) in self.unit.functions.iter().enumerate() {
            if f.owner == Owner::None && f.outer.is_none() && !f.name.is_empty() {
                self.unit.exports.push((f.name.clone(), unit::Ex::Function(i as u32)));
            }
        }
        self.unit.swift = Some(Box::new(self.file));
        self.unit
    }

    fn name(&self, id: NodeId) -> Name {
        self.tree.name(id).into()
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
        self.spelled(&mut Text { rest: self.tree.name(id), depth: 0 })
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
        t.eat("~");
        t.skip(&["inout", "some", "any", "each", "repeat", "borrowing", "consuming", "sending", "isolated", "__owned", "__shared", "nonisolated"]);
        let mut out = if t.eat("[") {
            let first = self.spelled(t);
            let second = t.eat(":").then(|| self.spelled(t));
            t.eat("]");
            match second {
                Some(value) => plain("Dictionary", vec![first, value]),
                None => plain("Array", vec![first]),
            }
        } else if t.eat("(") {
            let parts = self.listed(t);
            t.skip(&["async", "throws", "rethrows"]);
            for word in ["async", "throws", "rethrows"] {
                if t.eat(word) && t.eat("(") {
                    self.listed(t);
                }
            }
            if t.eat("->") {
                let ret = self.spelled(t);
                t.depth -= 1;
                return Type::Fun(parts.into_iter().map(|p| p.1).collect(), ret.into());
            }
            match parts.len() {
                1 => parts.into_iter().next().map_or(Type::No, |p| p.1),
                _ => Type::Tuple(parts.into()),
            }
        } else {
            self.path(t)
        };
        loop {
            if t.eat("?") {
                out = Type::Opt(out.into());
            } else if t.eat("!") || t.eat("...") {
            } else if t.eat("&") {
                let more = self.spelled(t);
                out = Type::And(vec![out, more].into());
            } else if t.eat(".Type") || t.eat(".Protocol") {
                out = Type::Meta(out.into());
            } else {
                break;
            }
        }
        t.depth -= 1;
        out
    }

    /// The parts of a tuple until its end.
    fn listed(&self, t: &mut Text<'_>) -> Vec<(Name, Type)> {
        let mut out = Vec::new();
        while !t.eat(")") && !t.rest.is_empty() {
            let before = t.rest;
            // `(name: Type)`, `(_ name: Type)`
            let mut name = t.word();
            if name == "_" {
                t.word();
            }
            if name.is_empty() || !t.eat(":") {
                t.rest = before;
                name = "";
            }
            out.push((if name == "_" { "" } else { name }.into(), self.spelled(t)));
            if !t.eat(",") && !t.rest.starts_with(')') {
                t.rest = "";
            }
        }
        out
    }

    fn path(&self, t: &mut Text<'_>) -> Type {
        let mut parts: Vec<(Name, Arc<[Type]>)> = Vec::new();
        loop {
            let (before, word) = (t.rest, t.word());
            if word.is_empty() {
                t.rest = "";
                return Type::No;
            }
            if matches!(word, "Type" | "Protocol") && !parts.is_empty() {
                t.rest = before;
                let inner = Self::ended(&self.params, self.scope, parts);
                return Type::Meta(inner.into()).also(|| t.word());
            }
            let mut args = Vec::new();
            if t.eat("<") {
                while !t.eat(">") && !t.rest.is_empty() {
                    args.push(self.spelled(t));
                    if !t.eat(",") && !t.rest.starts_with('>') {
                        t.rest = "";
                    }
                }
            }
            parts.push((word.into(), args.into()));
            if !t.eat(".") {
                break;
            }
        }
        Self::ended(&self.params, self.scope, parts)
    }

    fn ended(params: &[(Name, Name)], scope: u32, parts: Vec<(Name, Arc<[Type]>)>) -> Type {
        match params.iter().rev().find(|(n, _)| *n == parts[0].0) {
            Some((_, own)) => Type::Var(own.clone(), parts[1..].iter().map(|p| p.0.clone()).collect()),
            None => Type::Named(scope, parts.into()),
        }
    }

    /// Declares the type parameters of `owner`; the caller drops them. Those that
    /// only a `where` mentions come apart.
    fn type_params(&mut self, owner: NodeId, path: &str) -> (Vec<Name>, Vec<(Name, Name)>) {
        let (mut own, mut held) = (Vec::new(), Vec::new());
        let list = self.all(owner, Role::TypeParam);
        let mut names = Vec::new();
        for p in &list {
            // `Self.Element` is about `Self`, `Element` about itself.
            let (base, name): (Name, Name) = (self.name(*p), format!("{}@{path}#{owner}.{:x}", self.name(*p), self.mark).into());
            if self.tree.node(*p).is(flag::HELD) {
                held.push((name.clone(), base.clone()));
            } else {
                own.push(name.clone());
            }
            names.push(name.clone());
            self.params.push((base, name));
        }
        for (p, own) in list.iter().zip(&names) {
            for bound in self.tree.children(*p) {
                let text = self.tree.name(bound);
                // `.Element==Int`, `==Int`, `P`
                let head = text.find("==").filter(|i| text[..*i].chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_')));
                let cut = match head {
                    Some(i) => Some((i, i + 2, true)),
                    None if text.starts_with('.') => text.find(':').map(|i| (i, i + 1, false)),
                    None => None,
                };
                let (path, same, ty) = match cut {
                    Some((to, from, same)) => {
                        let path = text[..to].split('.').filter(|s| !s.is_empty()).map(Into::into).collect();
                        (path, same, self.spelled(&mut Text { rest: &text[from..], depth: 0 }))
                    }
                    None => (Vec::new(), false, self.ty(bound)),
                };
                self.file.bounds.push(Bound { name: own.clone(), path, same, ty });
            }
        }
        (own, held)
    }

    // ---------------------------------------------------------------- scopes

    fn within<T>(&mut self, place: Place, work: impl FnOnce(&mut Self) -> T) -> T {
        let up = std::mem::replace(&mut self.scope, slot(&self.file.scopes));
        self.file.scopes.push(Scope { place, up, near: Vec::new() });
        let out = work(self);
        self.scope = up;
        out
    }

    fn framed<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        self.frames.push(Vec::new());
        let out = work(self);
        self.frames.pop();
        out
    }

    fn var(&mut self, ty: Type, value: Ex) -> u32 {
        self.file.vars.push(Var { ty, value, param: None, kept: Type::No });
        slot(&self.file.vars) - 1
    }

    fn bind(&mut self, name: Name, to: Bind) {
        self.frames.last_mut().expect("a frame").push((name, to));
    }

    fn found(&self, name: &str) -> Option<Bind> {
        self.frames.iter().rev().flat_map(|f| f.iter().rev()).find(|(n, _)| **n == *name).map(|b| b.1)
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

    fn a_class(&mut self, id: NodeId) {
        let (tree, node) = (self.tree, *self.tree.node(id));
        let (name, index) = (self.name(id), slot(&self.unit.classes));
        let short: Name = name.rsplit('.').next().unwrap_or("").into();
        let path = self.path_of(&name);
        let mut decl = ClassDecl::new(short, path.clone(), id, (node.start, node.end), node.op, self.class);
        decl.value = matches!(node.op, Op::Struct | Op::Enum) && !self.is_reference(id);
        decl.partial = node.op == Op::Impl;
        let depth = self.params.len();
        let held;
        (decl.vars, held) = self.type_params(id, &path);
        self.unit.classes.push(decl);
        let class = Class { scope: NOWHERE, bases: vec![], alias: Type::No, of: Type::No, fields: vec![], fixed: vec![], parts: vec![], held };
        self.file.classes.push(class);
        if self.function.is_some() && !name.is_empty() {
            let scope = self.scope as usize;
            self.file.scopes[scope].near.push((name.clone(), index));
        }
        for d in self.all(id, Role::Decorator) {
            self.value(d, &Want::No);
        }
        if node.op == Op::Impl {
            // `extension Array<Int>`: what it is of is written as a type.
            self.file.classes[index as usize].of = match self.typed(id) {
                Type::No => {
                    let mut parts = name.split('.').map(|n| (n.into(), [].into()));
                    Type::Named(self.scope, parts.by_ref().collect())
                }
                ty => ty,
            };
        }
        self.within(Place::Class(index), |r| {
            let form = &mut r.file.classes[index as usize];
            form.scope = r.scope;
            let bases: Vec<Type> = r.all(id, Role::Base).iter().map(|b| r.ty(*b)).collect();
            let alias = if node.op == Op::Alias { r.typed(id) } else { Type::No };
            let form = &mut r.file.classes[index as usize];
            (form.bases, form.alias) = (bases, alias);
            let (class, function) = (r.class.replace(index), r.function.take());
            let frames = std::mem::replace(&mut r.frames, vec![Vec::new()]);
            if let Some(body) = tree.child(id, Role::Body) {
                r.members(body, index);
            }
            r.frames = frames;
            (r.class, r.function) = (class, function);
        });
        self.params.truncate(depth);
    }

    fn is_reference(&self, id: NodeId) -> bool {
        let head = self.text(id);
        head[..head.find('{').unwrap_or(head.len())].split_whitespace().any(|w| matches!(w, "class" | "actor"))
    }

    fn members(&mut self, body: NodeId, class: u32) {
        let tree = self.tree;
        for item in tree.children(body).collect::<Vec<_>>() {
            match tree.node(item).kind {
                Kind::Let => self.a_property(item, class),
                // `#if`
                Kind::If => {
                    for role in [Role::Then, Role::Else] {
                        for part in self.all(item, role) {
                            if tree.node(part).kind == Kind::If {
                                self.members_of_if(part, class);
                            } else {
                                self.members(part, class);
                            }
                        }
                    }
                }
                _ => {
                    self.value(item, &Want::No);
                }
            }
        }
    }

    fn members_of_if(&mut self, id: NodeId, class: u32) {
        for part in [Role::Then, Role::Else].into_iter().flat_map(|r| self.all(id, r)).collect::<Vec<_>>() {
            if self.tree.node(part).kind == Kind::If {
                self.members_of_if(part, class);
            } else {
                self.members(part, class);
            }
        }
    }

    /// The type that keeps a property: `@State`.
    fn kept(&mut self, id: NodeId) -> Type {
        let mut out = Type::No;
        for d in self.all(id, Role::Decorator) {
            self.value(d, &Want::No);
            let name = self.tree.name(d);
            let known = name.starts_with(char::is_uppercase) && !matches!(name, "MainActor" | "IBOutlet" | "IBInspectable" | "NSManaged" | "GKInspectable" | "NSCopying");
            if known && out == Type::No {
                out = self.spelled(&mut Text { rest: name, depth: 0 });
            }
        }
        out
    }

    fn a_property(&mut self, id: NodeId, class: u32) {
        let (tree, node) = (self.tree, *self.tree.node(id));
        let constant = node.is(flag::STATIC) && self.unit.classes[class as usize].op == Op::Enum && self.text(id).split(['=', '(']).next().is_some_and(|t| !t.contains("static "));
        let ty = match self.typed(id) {
            Type::No if constant => plain("Self", vec![]).at(self.scope),
            ty => ty,
        };
        let kept = self.kept(id);
        let want = if constant { Want::No } else { Want::Ty(ty.clone()) };
        let given = tree.child(id, Role::Value);
        let value = given.map_or(Ex::No, |v| self.framed(|r| r.value(v, &want)));
        // `let a = 1` is no part of what builds the value.
        let part = !node.is(flag::STATIC) && !(node.is(flag::VALUED) && given.is_some());
        for (name, var) in self.targets(id, ty, value) {
            self.file.vars[var as usize].kept = kept.clone();
            self.unit.classes[class as usize].fields.push((name.clone(), unit::Ex::Unknown));
            let form = &mut self.file.classes[class as usize];
            form.fields.push(var);
            form.fixed.push(node.is(flag::STATIC));
            if part {
                form.parts.push(name);
            }
        }
    }

    /// One variable per name that a declaration gives.
    fn targets(&mut self, id: NodeId, ty: Type, value: Ex) -> Vec<(Name, u32)> {
        let targets = self.all(id, Role::Target);
        let several = targets.len() > 1;
        let value = Arc::new(value);
        let mut out = Vec::new();
        for (i, target) in targets.into_iter().enumerate() {
            let (ty, value) = match several {
                true => match &ty {
                    Type::Tuple(parts) => (parts.get(i).map_or(Type::No, |p| p.1.clone()), Ex::Part(value.clone(), i as u16)),
                    _ => (Type::No, Ex::Part(value.clone(), i as u16)),
                },
                false => (ty.clone(), (*value).clone()),
            };
            self.taken(target, ty, value, &mut out);
        }
        out
    }

    fn taken(&mut self, target: NodeId, ty: Type, value: Ex, out: &mut Vec<(Name, u32)>) {
        match self.tree.node(target).kind {
            Kind::Name => {
                let var = self.var(ty, value);
                out.push((self.name(target), var));
            }
            Kind::Tuple => {
                let value = Arc::new(value);
                for (i, part) in self.tree.children(target).collect::<Vec<_>>().into_iter().enumerate() {
                    self.taken(part, Type::No, Ex::Part(value.clone(), i as u16), out);
                }
            }
            _ => {}
        }
    }

    /// The name given to a lambda by the let that holds it, outside any function:
    /// `let f: () -> Bool = { … }` at the top, or in a type.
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
        let name: Name = if lambda && self.function.is_none() { self.held_name(id) } else if lambda { "".into() } else { name };
        let owner = match self.class {
            Some(c) if method => Owner::Class(c),
            _ => Owner::None,
        };
        let path = self.path_of(&name);
        let mut decl = FnDecl::new(name.clone(), path.clone(), id, (node.start, node.end), owner.clone());
        decl.flags = node.flags;
        decl.variant = unit::variant(self.tree, &self.parents, id);
        decl.outer = self.function;
        decl.within = self.class;
        decl.passed = match want {
            Want::Arg(site, at) if lambda => Some((*site, *at)),
            _ => None,
        };
        decl.receiver = if owner == Owner::None || node.is(flag::STATIC) { Receiver::None } else { Receiver::Object };
        let depth = self.params.len();
        let held;
        (decl.vars, held) = self.type_params(id, &path);
        for (own, base) in held {
            // What the name is for whoever does not see this `where`.
            let around = Self::ended(&self.params[..depth], self.scope, vec![(base, [].into())]);
            self.file.held.push((own, around));
        }
        self.unit.functions.push(decl);
        let head = self.text(id);
        let fails = node.is(flag::CONSTRUCTOR) && head[..head.find('(').unwrap_or(0)].contains('?');
        self.file.functions.push(Func { scope: self.scope, params: vec![], keys: vec![], ret: Type::No, gives: vec![], want: want.clone(), fails });
        for d in self.all(id, Role::Decorator) {
            self.value(d, &Want::No);
        }
        if owner == Owner::None && self.function.is_some() && !lambda {
            self.bind(name, Bind::Function(index));
        }
        self.within(Place::Function, |r| {
            r.frames.push(Vec::new());
            let function = r.function.replace(index);
            r.parameters(id, index, lambda);
            // `case a(Int)` makes a value of the enum.
            let whole = flag::METHOD | flag::STATIC | flag::DECLARATION;
            let case = node.flags == whole && !r.text(id).contains("func ");
            r.file.functions[index as usize].ret = if case { plain("Self", vec![]).at(r.scope) } else { r.typed(id) };
            r.unit.functions[index as usize].annotated = tree.child(id, Role::Type).is_some();
            if let Some(body) = tree.child(id, Role::Body) {
                r.framed(|r| r.block(body));
            }
            r.function = function;
            r.frames.pop();
        });
        self.params.truncate(depth);
        index
    }

    fn parameters(&mut self, id: NodeId, index: u32, lambda: bool) {
        let tree = self.tree;
        for (at, p) in self.all(id, Role::Param).into_iter().enumerate() {
            let (node, name, mut ty) = (*tree.node(p), self.name(p), self.typed(p));
            for d in self.all(p, Role::Decorator) {
                self.value(d, &Want::No);
            }
            // What is given is the value, not what computes it.
            if self.text(p).contains("@autoclosure") {
                if let Type::Fun(_, gives) = &ty {
                    ty = (**gives).clone();
                }
            }
            let default = tree.child(p, Role::Default).map(|d| self.value(d, &Want::Ty(ty.clone())));
            if node.is(flag::VARIADIC) {
                ty = plain("Array", vec![ty]);
            }
            let var = self.var(ty, Ex::No);
            self.file.vars[var as usize].param = lambda.then_some((index, at as u16));
            // `subscript(i: Int)` and `+` take no name unless one is written.
            let bare = lambda || !tree.name(id).starts_with(|c: char| c.is_alphabetic() || c == '_') || tree.name(id) == "subscript";
            let key: Name = tree.child(p, Role::Key).map_or(if bare { "".into() } else { name.clone() }, |k| self.name(k));
            let func = &mut self.file.functions[index as usize];
            func.params.push(var);
            func.keys.push(if &*key == "_" { "".into() } else { key });
            self.unit.functions[index as usize].params.push(ParamDecl {
                default: default.map(|_| unit::Ex::Unknown),
                variadic: node.is(flag::VARIADIC),
                ..ParamDecl::new(name.clone())
            });
            self.bind(name, Bind::Var(var));
        }
    }

    // ------------------------------------------------------------ statements

    fn block(&mut self, id: NodeId) -> Ex {
        let mut last = Ex::No;
        for item in self.tree.children(id).collect::<Vec<_>>() {
            last = self.value(item, &Want::No);
        }
        last
    }

    /// A block or a single value, in a frame of its own.
    fn branch(&mut self, id: NodeId, want: &Want) -> Ex {
        self.framed(|r| match r.tree.node(id).kind {
            Kind::Block => {
                let items: Vec<NodeId> = r.tree.children(id).collect();
                let Some((last, others)) = items.split_last() else { return Ex::No };
                for item in others {
                    r.value(*item, &Want::No);
                }
                r.value(*last, want)
            }
            _ => r.value(id, want),
        })
    }

    fn a_let(&mut self, id: NodeId) {
        let (tree, ty) = (self.tree, self.typed(id));
        let kept = self.kept(id);
        let value = tree.child(id, Role::Value).map_or(Ex::No, |v| self.value(v, &Want::Ty(ty.clone())));
        let top = self.function.is_none() && self.class.is_none() && self.frames.len() == 1;
        for (name, var) in self.targets(id, ty, value) {
            self.file.vars[var as usize].kept = kept.clone();
            if top {
                self.file.tops.push((name.clone(), var));
                self.unit.exports.push((name, unit::Ex::Unknown));
            } else {
                self.bind(name, Bind::Var(var));
            }
        }
    }

    /// What a condition asks, and the names it gives to what follows.
    fn asked(&mut self, id: NodeId) {
        let (tree, node) = (self.tree, *self.tree.node(id));
        match (node.kind, node.op) {
            (Kind::Binary, Op::And) => {
                // As deep as there are conditions.
                let (mut rest, mut at) = (Vec::new(), id);
                while (tree.node(at).kind, tree.node(at).op) == (Kind::Binary, Op::And) {
                    rest.extend(tree.child(at, Role::Right));
                    match tree.child(at, Role::Left) {
                        Some(left) => at = left,
                        None => break,
                    }
                }
                for one in [at].into_iter().chain(rest.into_iter().rev()) {
                    self.asked(one);
                }
            }
            (Kind::Let, _) => {
                let ty = self.typed(id);
                let given = tree.child(id, Role::Value).map_or(Ex::No, |v| self.value(v, &Want::No));
                let Some(target) = tree.child(id, Role::Target) else { return };
                if self.text(id).starts_with("case") {
                    return self.pattern(target, &given);
                }
                let mut out = Vec::new();
                self.taken(target, ty, Ex::Some(given.into()), &mut out);
                for (name, var) in out {
                    self.bind(name, Bind::Var(var));
                }
            }
            _ => {
                self.value(id, &Want::No);
            }
        }
    }

    fn an_if(&mut self, id: NodeId, want: &Want) -> Ex {
        let tree = self.tree;
        let (cond, then, other) = (tree.child(id, Role::Cond), tree.child(id, Role::Then), tree.child(id, Role::Else));
        if tree.node(id).op == Op::Preproc {
            let mut out = Ex::No;
            for part in [then, other].into_iter().flatten() {
                out = if tree.node(part).kind == Kind::Block { self.block(part) } else { self.value(part, want) };
            }
            return out;
        }
        if let Some(inner) = cond.filter(|_| self.text(id).starts_with("guard")).and_then(|c| tree.child(c, Role::Value)) {
            // The names are for what follows, not for the block.
            let from = self.frames.last().map_or(0, Vec::len);
            self.asked(inner);
            let kept = self.frames.last_mut().map(|f| f.split_off(from)).unwrap_or_default();
            then.map(|t| self.branch(t, &Want::No));
            self.frames.last_mut().expect("a frame").extend(kept);
            return Ex::No;
        }
        let mut parts = Vec::new();
        self.framed(|r| {
            cond.into_iter().for_each(|c| r.asked(c));
            parts.extend(then.map(|t| r.branch(t, want)));
        });
        parts.extend(other.map(|t| self.branch(t, want)));
        if other.is_none() { Ex::No } else { Ex::Either(parts.into()) }
    }

    fn a_loop(&mut self, id: NodeId) {
        let tree = self.tree;
        self.framed(|r| {
            let iter = tree.child(id, Role::Iter).map_or(Ex::No, |i| r.value(i, &Want::No));
            // `for (i, x) in xs.enumerated()`: the pair is an offset and an element of `xs`.
            let element = match &iter {
                Ex::Site(site) => match r.file.calls.get(*site as usize) {
                    Some(call) if call.args.is_empty() => match &call.callee {
                        Callee::Member(of, name) if &**name == "enumerated" => {
                            Ex::Tuple(vec![("offset".into(), Ex::Lit(Op::Int)), ("element".into(), Ex::Elem(of.clone().into()))].into())
                        }
                        _ => Ex::Elem(iter.clone().into()),
                    },
                    _ => Ex::Elem(iter.clone().into()),
                },
                _ => Ex::Elem(iter.clone().into()),
            };
            let targets = r.all(id, Role::Target);
            match targets.as_slice() {
                [one] if tree.node(*one).kind != Kind::Name => r.pattern(*one, &element),
                _ => {
                    let ty = r.typed(id);
                    for (name, var) in r.targets(id, ty, element) {
                        r.bind(name, Bind::Var(var));
                    }
                }
            }
            let (cond, after) = (tree.child(id, Role::Cond), tree.node(id).op == Op::DoWhile);
            if let Some(cond) = cond.filter(|_| !after) {
                r.asked(cond);
            }
            for body in r.all(id, Role::Body) {
                r.branch(body, &Want::No);
            }
            if let Some(cond) = cond.filter(|_| after) {
                r.value(cond, &Want::No);
            }
        });
    }

    /// The names that a pattern binds, and what each then holds.
    fn pattern(&mut self, id: NodeId, of: &Ex) {
        stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || self.matched(id, of));
    }

    fn matched(&mut self, id: NodeId, of: &Ex) {
        let (tree, node) = (self.tree, *self.tree.node(id));
        match node.kind {
            Kind::Type => {}
            Kind::NamedArg | Kind::Entry => {
                if let Some(value) = tree.child(id, Role::Value) {
                    self.pattern(value, of);
                }
            }
            Kind::Item => {
                let ty = tree.child(id, Role::Value).filter(|v| tree.node(*v).kind == Kind::Type).map_or(Type::No, |v| self.ty(v));
                let Some(target) = tree.child(id, Role::Target) else { return };
                match tree.node(target).kind {
                    Kind::Name => {
                        let var = self.var(ty.clone(), if ty == Type::No { of.clone() } else { Ex::Made(ty) });
                        self.bind(self.name(target), Bind::Var(var));
                    }
                    _ => self.pattern(target, &if ty == Type::No { of.clone() } else { Ex::Made(ty) }),
                }
            }
            Kind::Composite => {
                let case = tree.child(id, Role::Type).map_or("", |t| tree.name(t));
                let case: Name = case.rsplit('.').next().unwrap_or("").into();
                for (i, part) in tree.with_role(id, Role::Child).collect::<Vec<_>>().into_iter().enumerate() {
                    let of = match &*case {
                        "some" => Ex::Some(of.clone().into()),
                        _ => Ex::Case(of.clone().into(), case.clone(), i as u16),
                    };
                    self.pattern(part, &of);
                }
            }
            Kind::Tuple => {
                for (i, part) in tree.children(id).collect::<Vec<_>>().into_iter().enumerate() {
                    self.pattern(part, &Ex::Part(of.clone().into(), i as u16));
                }
            }
            Kind::Name if tree.name(id) == "_" => {}
            _ => {
                self.value(id, &Want::Like(of.clone().into()));
            }
        }
    }

    fn a_switch(&mut self, id: NodeId, want: &Want) -> Ex {
        let tree = self.tree;
        let of = self.sub(id, Role::Subject);
        let mut parts = Vec::new();
        for case in self.all(id, Role::Case) {
            parts.push(self.framed(|r| {
                for pattern in r.all(case, Role::Pattern) {
                    r.pattern(pattern, &of);
                }
                if let Some(guard) = tree.child(case, Role::Guard) {
                    r.value(guard, &Want::No);
                }
                tree.child(case, Role::Body).map_or(Ex::No, |b| r.branch(b, want))
            }));
        }
        Ex::Either(parts.into())
    }

    fn a_try(&mut self, id: NodeId, want: &Want) -> Ex {
        let tree = self.tree;
        let inside = tree.child(id, Role::Body).map_or(Ex::No, |b| self.branch(b, want));
        for catch in self.all(id, Role::Catch) {
            self.framed(|r| {
                let ty = match r.all(catch, Role::Type).as_slice() {
                    [one] if !r.tree.name(*one).contains('.') => r.ty(*one),
                    _ => plain("Error", vec![]),
                };
                if let Some(name) = tree.child(catch, Role::Target) {
                    let var = r.var(ty, Ex::No);
                    r.bind(r.name(name), Bind::Var(var));
                    if let Some(guard) = tree.child(catch, Role::Guard) {
                        match tree.child(guard, Role::Target).filter(|_| tree.node(guard).kind == Kind::Let) {
                            Some(target) => r.pattern(target, &Ex::Var(var)),
                            None => drop(r.value(guard, &Want::No)),
                        }
                    }
                }
                tree.child(catch, Role::Body).map(|b| r.branch(b, &Want::No));
            });
        }
        if tree.node(id).is(flag::VALUED) { Ex::Maybe(inside.into()) } else { Ex::No }
    }

    // ----------------------------------------------------------- expressions

    fn a_name(&mut self, id: NodeId) -> Ex {
        let name = self.name(id);
        match self.found(&name) {
            Some(Bind::Var(v)) => Ex::Var(v),
            Some(Bind::Function(f)) => Ex::Lambda(f),
            None if &*name == "self" => Ex::This(self.scope),
            None if &*name == "Self" => Ex::Static(plain("Self", vec![]).at(self.scope)),
            None => match name.starts_with(char::is_uppercase).then(|| Self::ended(&self.params, self.scope, vec![(name.clone(), [].into())])) {
                Some(ty @ Type::Var(..)) => Ex::Static(ty),
                _ => Ex::Name(self.scope, name),
            },
        }
    }

    fn sub(&mut self, id: NodeId, role: Role) -> Ex {
        self.tree.child(id, role).map_or(Ex::No, |c| self.value(c, &Want::No))
    }

    /// Does a `?` stand before one of the parts of `a?.b.c()`?
    fn chained(&self, id: NodeId) -> bool {
        let (tree, mut at) = (self.tree, id);
        loop {
            let node = tree.node(at);
            let next = match node.kind {
                Kind::Call => tree.child(at, Role::Callee),
                Kind::Member | Kind::Index => tree.child(at, Role::Object),
                _ => return false,
            };
            if node.is(flag::OPTIONAL) {
                return true;
            }
            match next {
                Some(next) => at = next,
                None => return false,
            }
        }
    }

    fn value(&mut self, id: NodeId, want: &Want) -> Ex {
        let out = self.inner(id, want);
        if matches!(self.tree.node(id).kind, Kind::Call | Kind::Member | Kind::Index) && self.chained(id) {
            return Ex::Maybe(out.into());
        }
        out
    }

    /// What is before a `.`: the rest of the chain says whether it may be missing.
    fn inner(&mut self, id: NodeId, want: &Want) -> Ex {
        stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || self.read(id, want))
    }

    /// `a` in `a.b`, `a?.b`
    fn before(&mut self, member: NodeId, object: NodeId, want: &Want) -> Ex {
        let of = self.inner(object, want);
        if self.tree.node(member).is(flag::OPTIONAL) { Ex::Some(of.into()) } else { of }
    }

    fn read(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, node) = (self.tree, *self.tree.node(id));
        match node.kind {
            Kind::Import => {
                let module = self.tree.name(id).split('.').next().unwrap_or("").into();
                if !self.file.imports.contains(&module) {
                    self.file.imports.push(module);
                }
            }
            Kind::Class => self.a_class(id),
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
            Kind::Return => {
                let want = self.function.map_or(Want::No, Want::Ret);
                let value = tree.child(id, Role::Value).map(|v| self.value(v, &want));
                if let Some(f) = self.function {
                    self.file.functions[f as usize].gives.push(value.unwrap_or(Ex::Tuple([].into())));
                }
                return Ex::Never;
            }
            Kind::Throw => {
                self.sub(id, Role::Value);
                return Ex::Never;
            }
            Kind::Break | Kind::Continue => return Ex::Never,
            Kind::Assign => {
                let targets: Vec<Ex> = self.all(id, Role::Target).into_iter().map(|t| self.value(t, &Want::No)).collect();
                let want = match targets.as_slice() {
                    [one] if *one != Ex::No => Want::Like(one.clone().into()),
                    _ => Want::No,
                };
                for value in self.all(id, Role::Value) {
                    self.value(value, &want);
                }
                return Ex::Tuple([].into());
            }
            Kind::Name => return self.a_name(id),
            Kind::This => {
                // `guard let self`
                return match self.found("self") {
                    Some(Bind::Var(v)) => Ex::Var(v),
                    _ => Ex::This(self.scope),
                };
            }
            Kind::Super => return Ex::Super(self.scope),
            Kind::Literal => return Ex::Lit(node.op),
            Kind::Template => {
                for part in self.all(id, Role::Part) {
                    self.value(part, &Want::No);
                }
                return Ex::Lit(Op::Str);
            }
            Kind::Call => return self.a_call(id, want),
            Kind::Member => {
                let name = self.name(id);
                return match tree.child(id, Role::Object) {
                    Some(object) => Ex::Member(self.before(id, object, want).into(), name),
                    None => Ex::Dot(name, want.clone().into()),
                };
            }
            Kind::Index => {
                let of = tree.child(id, Role::Object).map_or(Ex::No, |o| self.inner(o, &Want::No));
                let args = self.all(id, Role::Index);
                let args = args.into_iter().map(|a| Arg {
                    name: (tree.node(a).kind == Kind::NamedArg).then(|| self.name(a)),
                    value: self.value(a, &Want::No),
                    trailing: false,
                });
                let args: Vec<Arg> = args.collect();
                return Ex::Index(of.into(), args.into());
            }
            Kind::Binary => return self.binary(id, want),
            Kind::Unary => return self.unary(id, want),
            Kind::Cast => {
                let ty = self.typed(id);
                self.tree.child(id, Role::Value).map(|v| self.value(v, &Want::Ty(ty.clone())));
                return Ex::Made(if node.is(flag::OPTIONAL) { Type::Opt(ty.into()) } else { ty });
            }
            Kind::Type => return Ex::Static(self.ty(id)),
            Kind::List => {
                let want = Want::Elem(want.clone().into());
                let parts = tree.children(id).collect::<Vec<_>>();
                return Ex::List(parts.into_iter().map(|p| self.value(p, &want)).collect());
            }
            Kind::Map => {
                let (key, value) = (Want::Key(want.clone().into()), Want::Value(want.clone().into()));
                let mut out = Vec::new();
                for entry in tree.children(id).collect::<Vec<_>>() {
                    let k = tree.child(entry, Role::Key).map_or(Ex::No, |k| self.value(k, &key));
                    let v = tree.child(entry, Role::Value).map_or(Ex::No, |v| self.value(v, &value));
                    out.push((k, v));
                }
                return Ex::Map(out.into());
            }
            Kind::Tuple => {
                let mut out = Vec::new();
                for (i, part) in tree.children(id).collect::<Vec<_>>().into_iter().enumerate() {
                    let want = if *want == Want::No { Want::No } else { Want::Part(want.clone().into(), i as u16) };
                    let name = if tree.node(part).kind == Kind::Entry { self.name(part) } else { "".into() };
                    out.push((name, self.value(part, &want)));
                }
                return Ex::Tuple(out.into());
            }
            Kind::Range => {
                let lo = self.sub(id, Role::Lo);
                let like = if lo == Ex::No { Want::No } else { Want::Like(lo.clone().into()) };
                let hi = tree.child(id, Role::Hi).map_or(Ex::No, |h| self.value(h, &like));
                return Ex::Range(lo.into(), hi.into(), node.is(flag::INCLUSIVE));
            }
            Kind::Decorator => {
                for arg in self.all(id, Role::Arg) {
                    self.value(arg, &Want::No);
                }
            }
            Kind::NamedArg | Kind::Spread | Kind::Entry => return tree.child(id, Role::Value).map_or(Ex::No, |v| self.value(v, want)),
            Kind::Label => return tree.child(id, Role::Body).map_or(Ex::No, |b| self.value(b, want)),
            _ => {
                for child in tree.children(id).collect::<Vec<_>>() {
                    self.value(child, &Want::No);
                }
            }
        }
        Ex::No
    }

    fn binary(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, op) = (self.tree, self.tree.node(id).op);
        let (Some(l), Some(r)) = (tree.child(id, Role::Left), tree.child(id, Role::Right)) else { return Ex::No };
        if op == Op::InstanceOf {
            self.value(l, &Want::No);
            return Ex::Lit(Op::Bool);
        }
        let plain = matches!(op, Op::And | Op::Or);
        let like = |other: &Ex, own: &Want| match own {
            _ if plain || *other == Ex::No => Want::No,
            Want::No => Want::Like(other.clone().into()),
            own if op.compares() || op == Op::Nullish => {
                let _ = own;
                Want::Like(other.clone().into())
            }
            own => own.clone(),
        };
        // `.a == b`: the other side says of what.
        let dot = |id| matches!(tree.node(id).kind, Kind::Member) && tree.child(id, Role::Object).is_none();
        let (left, right) = if dot(l) {
            let right = self.value(r, &Want::No);
            (self.value(l, &like(&right, &Want::No)), right)
        } else {
            let left = self.value(l, if op == Op::Nullish || op.compares() || plain { &Want::No } else { want });
            let other = if op == Op::Nullish { Ex::Some(left.clone().into()) } else { left.clone() };
            let right = self.value(r, &like(&other, want));
            (left, right)
        };
        match op {
            Op::And | Op::Or => Ex::Lit(Op::Bool),
            _ if op.compares() => Ex::Lit(Op::Bool),
            Op::Nullish => Ex::Either(vec![right, Ex::Some(left.into())].into()),
            _ => Ex::Binary(op, left.into(), right.into()),
        }
    }

    fn unary(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, op) = (self.tree, self.tree.node(id).op);
        let Some(value) = tree.child(id, Role::Value) else { return Ex::No };
        match op {
            Op::Not => {
                self.value(value, &Want::No);
                Ex::Lit(Op::Bool)
            }
            Op::TypeOf => Ex::Meta(self.value(value, &Want::No).into()),
            Op::NonNull => Ex::Some(self.value(value, want).into()),
            // `#selector`
            Op::Ref => {
                self.value(value, &Want::No);
                Ex::No
            }
            _ => self.value(value, want),
        }
    }

    fn a_call(&mut self, id: NodeId, want: &Want) -> Ex {
        let (tree, node) = (self.tree, *self.tree.node(id));
        let Some(callee) = tree.child(id, Role::Callee) else { return Ex::No };
        let what = *tree.node(callee);
        let name = self.name(callee);
        let mut types: Vec<Type> = self.all(id, Role::Type).into_iter().map(|t| self.ty(t)).collect();
        let args = self.all(id, Role::Arg);
        // `type(of: a)`
        if &*name == "type" && what.kind == Kind::Name && args.len() == 1 && self.tree.name(args[0]) == "of" {
            return Ex::Meta(self.value(args[0], &Want::No).into());
        }
        let reached = match what.kind {
            Kind::Name => match self.a_name(callee) {
                Ex::Lambda(f) => Callee::Local(f),
                Ex::Name(scope, name) => Callee::Name(scope, name),
                value @ Ex::Static(_) => {
                    types.clear();
                    Callee::Value(value)
                }
                value => Callee::Value(value),
            },
            Kind::Member => match tree.child(callee, Role::Object) {
                Some(object) => Callee::Member(self.before(callee, object, want), name.clone()),
                None => Callee::Dot(name.clone()),
            },
            _ => Callee::Value(self.inner(callee, &Want::No)),
        };
        let site = slot(&self.file.calls);
        self.file.calls.push(Call { callee: reached, types, args: vec![], want: want.clone(), scope: self.scope });
        let said = if what.kind == Kind::Member { unit::Ex::Member(unit::Ex::Unknown.into(), name) } else { unit::Ex::Name(name) };
        self.unit.calls.push(CallSite { node: id, span: (node.start, node.end), at: crate::unit::callee_at(tree, id), caller: self.function, callee: said, args: Arc::new([]), new: node.is(flag::NEW) });
        let mut own = Vec::new();
        for (i, arg) in args.into_iter().enumerate() {
            let named = tree.node(arg).kind == Kind::NamedArg;
            let inside = if named { tree.child(arg, Role::Value).unwrap_or(arg) } else { arg };
            own.push(Arg {
                name: named.then(|| self.name(arg)),
                trailing: tree.node(inside).kind == Kind::Function && self.behind(arg),
                value: self.value(arg, &Want::Arg(site, i as u16)),
            });
        }
        self.file.calls[site as usize].args = own;
        Ex::Site(site)
    }

    /// Is it a closure behind the parentheses of its call, or without any?
    fn behind(&self, arg: NodeId) -> bool {
        let start = self.tree.node(arg).start as usize;
        let before = self.source[..start].trim_end();
        // `f(a: { … })`: the name is inside too.
        self.text(arg).ends_with('}') && !before.ends_with(['(', ',', '['])
    }
}

trait Tune: Sized {
    fn at(self, scope: u32) -> Self;
    fn also<T>(self, then: impl FnOnce() -> T) -> Self {
        then();
        self
    }
}

impl Tune for Type {
    /// The same, seen from `scope`.
    fn at(self, scope: u32) -> Self {
        match self {
            Type::Named(_, parts) => Type::Named(scope, parts),
            other => other,
        }
    }
}
