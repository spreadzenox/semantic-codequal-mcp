//! One C or C++ file: its scopes, what they name, and its calls.
use super::form::*;
use crate::unit::{self, CallSite, ClassDecl, FnDecl, Name, Owner, ParamDecl, Receiver, Unit};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Sym, Tree, NONE};
use std::collections::HashMap;
use std::sync::Arc;

/// `__attribute__((weak))` among the attributes of a declaration.
fn attribute_weak(head: &str) -> bool {
    let mut at = 0;
    while let Some(found) = head[at..].find("__attribute__") {
        at += found;
        let segment = &head[at..];
        let segment = &segment[..segment.find("))").map_or(segment.len(), |e| e + 2)];
        if segment.split(|c: char| c != '_' && !c.is_alphanumeric()).any(|t| t == "weak") {
            return true;
        }
        at += 2;
    }
    false
}

struct Reader<'a> {
    tree: &'a Tree,
    source: &'a str,
    unit: Unit,
    out: File,
    /// Variables of the blocks around, innermost last.
    blocks: Vec<HashMap<Sym, u32>>,
    scope: u32,
    function: Option<u32>,
    /// Class without a name just read, by its number, and its end.
    nameless: Option<u32>,
    depth: u32,
    parents: Vec<NodeId>,
}

pub fn read(tree: &Tree, source: &str, path: &str, module: &str, library: bool) -> Unit {
    let mut r = Reader {
        tree,
        source,
        unit: Unit::new(tree.lang, path, module, library),
        out: File::default(),
        blocks: Vec::new(),
        scope: 0,
        function: None,
        nameless: None,
        depth: 0,
        parents: tree.parents(),
    };
    r.out.scopes.push(Scope {
        place: Place::File,
        up: 0,
        path: "".into(),
        hidden: false,
    });
    r.all(0);
    if tree.lang == Lang::Cpp {
        r.unit.uses.push("c++".into());
    }
    r.unit.c = Some(Box::new(r.out));
    r.unit
}

fn join(path: &str, name: &str) -> Name {
    match (path.is_empty(), name.is_empty()) {
        (true, _) => name.into(),
        (_, true) => path.into(),
        _ => format!("{path}.{name}").into(),
    }
}

fn bare(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b == b'_' || b == b'$' || b.is_ascii_alphanumeric() || b >= 128)
}

impl Reader<'_> {
    fn kids(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.children(id).collect()
    }

    fn all(&mut self, id: NodeId) {
        for kid in self.kids(id) {
            self.ex(kid);
        }
    }

    fn text(&self, from: u32, to: u32) -> &str {
        self.source.get(from as usize..to as usize).unwrap_or("")
    }

    fn slice(&self, id: NodeId) -> &str {
        let node = self.tree.node(id);
        self.text(node.start, node.end)
    }

    fn enter(&mut self, place: Place, name: &str, hidden: bool) -> u32 {
        let up = self.scope;
        let around = &self.out.scopes[up as usize];
        let scope = Scope {
            place,
            up,
            path: if matches!(place, Place::Function(_)) {
                around.path.clone()
            } else {
                join(&around.path, name)
            },
            hidden: hidden || around.hidden,
        };
        self.out.scopes.push(scope);
        self.scope = self.out.scopes.len() as u32 - 1;
        up
    }

    fn name(&mut self, scope: u32, name: &str, what: What) {
        if !name.is_empty() {
            self.out.names.push(Named {
                scope,
                name: name.into(),
                what,
            });
        }
    }

    fn var(&mut self, ty: Type, value: Ex, local: bool) -> u32 {
        self.out.vars.push(Var {
            scope: self.scope,
            ty,
            value,
            local,
        });
        self.out.vars.len() as u32 - 1
    }

    fn local(&self, sym: Sym) -> Option<u32> {
        self.blocks.iter().rev().find_map(|b| b.get(&sym).copied())
    }

    fn block(&mut self, id: NodeId) -> Ex {
        self.blocks.push(HashMap::new());
        let mut last = Ex::No;
        for kid in self.kids(id) {
            last = self.ex(kid);
        }
        self.blocks.pop();
        last
    }

    /// The type a `Type` node writes; reads the calls and classes inside it.
    fn ty(&mut self, id: NodeId) -> Type {
        let text = self.tree.name(id);
        let nameless = self.nameless.take();
        let mut inside = Vec::new();
        for kid in self.kids(id) {
            if self.tree.node(kid).kind == Kind::Type {
                self.ty(kid);
            } else {
                inside.push(self.ex(kid));
            }
        }
        for word in ["struct", "union", "enum", "class"] {
            let Some(rest) = text.trim_start_matches("const ").strip_prefix(word) else {
                continue;
            };
            if !rest.starts_with(|c: char| c == '_' || c == ':' || c.is_alphanumeric() || c == ' ')
            {
                // `struct { … } a, *b;`
                let class = self.nameless.take().or(nameless);
                if text.starts_with(word) {
                    self.nameless = class;
                }
                let Some(class) = class else { return Type::No };
                return Parser::new(&format!("a{rest}"))
                    .whole()
                    .over(&Type::Local(class));
            }
        }
        let ty = Parser::new(text).whole();
        let of = ["decltype", "typeof", "__typeof"]
            .iter()
            .any(|w| text.starts_with(w));
        match inside.into_iter().next() {
            Some(ex) if of && ex != Ex::No => Type::Of(ex.into()),
            _ => ty,
        }
    }

    fn ty_of(&mut self, id: NodeId) -> Type {
        self.tree
            .child(id, Role::Type)
            .map_or(Type::No, |t| self.ty(t))
    }

    fn type_params(&self, id: NodeId) -> Vec<Name> {
        let params = self.tree.with_role(id, Role::TypeParam);
        params.map(|p| self.tree.name(p).into()).collect()
    }

    /// `template <>` with nothing between.
    fn special(&self, id: NodeId) -> bool {
        let before = self
            .source
            .get(..self.tree.node(id).start as usize)
            .unwrap_or("");
        let before = before.trim_end();
        before.ends_with('>') && {
            let inner = before[..before.len() - 1].trim_end();
            inner.ends_with('<') && inner[..inner.len() - 1].trim_end().ends_with("template")
        }
    }

    fn import(&mut self, id: NodeId) {
        let path: Name = self.tree.name(id).into();
        let text = self.slice(id);
        if text.trim_start().starts_with('#') {
            let angle = text.contains('<');
            self.out.includes.push((path, angle));
            return;
        }
        let name = self
            .tree
            .children(id)
            .next()
            .map_or("*", |n| self.tree.name(n));
        let scope = self.scope;
        self.out.usings.push(Using {
            scope,
            path,
            name: name.into(),
        });
    }

    fn class(&mut self, id: NodeId) {
        let node = *self.tree.node(id);
        let name = self.tree.name(id).to_owned();
        match node.op {
            Op::Namespace => {
                let up = self.scope;
                let mut parts = name.split('.').peekable();
                let nameless = name.is_empty();
                let before = self
                    .text(node.start.saturating_sub(12), node.start)
                    .trim_end();
                if before.ends_with("inline") || self.slice(id).starts_with("inline") {
                    return self.all(id);
                }
                while let Some(part) = parts.next() {
                    let scope = self.scope;
                    self.name(scope, part, What::Space);
                    self.enter(Place::Space, part, nameless);
                    if parts.peek().is_none() {
                        self.all(id);
                    }
                }
                self.scope = up;
                return;
            }
            Op::Alias => {
                let vars = self.type_params(id);
                let ty = self.ty_of(id);
                let scope = self.scope;
                let index = self.unit.classes.len() as u32;
                self.unit.classes.push(ClassDecl::new(
                    name.as_str().into(),
                    join(&self.out.scopes[scope as usize].path, &name),
                    id,
                    (self.tree.node(id).start, self.tree.node(id).end),
                    Op::Alias,
                    None,
                ));
                self.out.classes.push(Class {
                    scope,
                    vars: Vec::new(),
                    bases: Vec::new(),
                    special: false,
                    forward: false,
                });
                self.name(scope, &name, What::Alias(ty.into(), vars.into(), index));
                return;
            }
            _ => {}
        }
        let index = self.unit.classes.len() as u32;
        let vars = self.type_params(id);
        let head = self.slice(id);
        let head = &head[..head.find(['{', ';']).unwrap_or(head.len())];
        let scoped = head.starts_with("enum class") || head.starts_with("enum struct");
        let short = name.rsplit('.').next().unwrap_or("");
        let args = !short.is_empty()
            && head
                .find(short)
                .is_some_and(|at| head[at + short.len()..].trim_start().starts_with('<'));
        let special = args || vars.is_empty() && self.special(id);
        let path = join(&self.out.scopes[self.scope as usize].path, &name);
        let outer = match self.out.scopes[self.scope as usize].place {
            Place::Class(c) => Some(c),
            _ => None,
        };
        self.unit
            .classes
            .push(ClassDecl::new(short.into(), path, id, (node.start, node.end), node.op, outer));
        self.out.classes.push(Class {
            scope: 0,
            vars: vars.clone(),
            bases: Vec::new(),
            special,
            forward: node.is(flag::DECLARATION),
        });
        let around = self.scope;
        self.name(around, &name, What::Class(index));
        let bases: Vec<_> = self.tree.with_role(id, Role::Base).collect();
        let bases: Vec<_> = bases.into_iter().map(|b| self.ty(b)).collect();
        // `struct { int a; };` in a class: its fields are those of the class.
        let flat = name.is_empty() && node.op != Op::Enum && !self.names_a_field(id);
        if !flat {
            self.enter(Place::Class(index), &name, false);
        }
        let scope = self.scope;
        for v in &vars {
            self.name(scope, v, What::Param);
        }
        let class = &mut self.out.classes[index as usize];
        class.scope = scope;
        if node.op != Op::Enum {
            class.bases = bases;
        }
        let blocks = std::mem::take(&mut self.blocks);
        let function = self.function.take();
        for body in self.tree.with_role(id, Role::Body).collect::<Vec<_>>() {
            for kid in self.kids(body) {
                self.ex(kid);
                if node.op == Op::Enum && self.tree.node(kid).kind == Kind::Let {
                    // The type of `A` in `enum E { A }` is `E`.
                    let Some(target) = self.tree.child(kid, Role::Target) else {
                        continue;
                    };
                    let var = self.out.vars.len() as u32 - 1;
                    self.out.vars[var as usize].ty = Type::Local(index);
                    if !scoped {
                        let text = self.tree.name(target).to_owned();
                        self.name(around, &text, What::Var(var));
                    }
                }
            }
        }
        self.blocks = blocks;
        self.function = function;
        self.scope = around;
        self.nameless = (name.is_empty() && !flat).then_some(index);
    }

    /// Is this class without a name the type of what follows?
    fn names_a_field(&self, id: NodeId) -> bool {
        let next = id + self.tree.node(id).size;
        let Some(node) = self.tree.nodes.get(next as usize) else {
            return false;
        };
        let from = self.tree.node(id);
        let inside = node.start <= from.start && node.end >= from.end
            || from.role == Role::Child && {
                let between = self.text(from.end, node.start.max(from.end));
                node.start >= from.end && between.trim().is_empty()
            };
        node.kind == Kind::Let
            && inside
            && self.tree.child(next, Role::Type).is_some_and(|t| {
                let text = self.tree.name(t).trim_start_matches("const ");
                ["struct", "union", "class"].iter().any(|w| {
                    text.strip_prefix(w)
                        .is_some_and(|r| !r.starts_with(|c: char| c == '_' || c.is_alphanumeric()))
                })
            })
    }

    /// `f(…) const override`: what follows the parameters.
    fn tail(&self, id: NodeId, name: &str) -> String {
        let node = self.tree.node(id);
        let end = self
            .tree
            .child(id, Role::Body)
            .map_or(node.end, |b| self.tree.node(b).start);
        let last = self
            .tree
            .with_role(id, Role::Param)
            .last()
            .map(|p| self.tree.node(p).end);
        let (from, mut depth) = match last {
            Some(end) => (end, 1),
            None => {
                let text = self.text(node.start, end);
                let at = text.find(name).map_or(0, |i| i + name.len());
                (node.start + at as u32, 0)
            }
        };
        let text = self.text(from, end);
        let mut out = String::new();
        for c in text.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '{' | ';' if depth == 0 => break,
                _ if depth == 0 => out.push(c),
                _ => {}
            }
        }
        out
    }

    /// `__attribute__((weak))`, `__weak`, `#pragma weak`, `WEAK` or
    /// `[[gnu::weak]]` on this declaration: a strong definition replaces it.
    fn weak_decl(&self, id: NodeId, short: &str) -> bool {
        let pragma = self.source.lines().any(|line| {
            let rest = line.trim_start().strip_prefix("#pragma").map(str::trim_start).and_then(|r| r.strip_prefix("weak"));
            rest.is_some_and(|r| {
                let word = r.split(|c: char| !(c == '_' || c.is_alphanumeric() || c == ':')).next().unwrap_or("");
                word.rsplit("::").next() == Some(short)
            })
        });
        if pragma {
            return true;
        }
        let node = self.tree.node(id);
        let body = self.tree.child(id, Role::Body).map_or(node.end, |b| self.tree.node(b).start);
        let start = (node.start as usize).min(self.source.len());
        let from = self.source[..start].rfind([';', '}', '{']).map_or(0, |at| at + 1);
        let head = &self.source[from..(body as usize).min(self.source.len())];
        let word = |w: &str| head.split(|c: char| c != '_' && !c.is_alphanumeric()).any(|t| t == w);
        word("__weak") || word("WEAK") || head.contains("gnu::weak") || attribute_weak(head)
    }

    fn function(&mut self, id: NodeId) -> u32 {
        let tree = self.tree;
        let node = *tree.node(id);
        let full = tree.name(id).to_owned();
        let index = self.unit.functions.len() as u32;
        let lambda = node.is(flag::LAMBDA);
        let invoked = full.contains('(') && !full.contains("operator");
        let (owner, short) = match full.rsplit_once('.') {
            Some((owner, short)) if !invoked && !full.contains("operator") => (Some(owner), short),
            _ => match full.find(".operator") {
                Some(at) if !invoked => (Some(&full[..at]), &full[at + 1..]),
                _ => (None, full.as_str()),
            },
        };
        let mut around = self.scope;
        let place = self.out.scopes[around as usize].place;
        let mut class = match place {
            Place::Class(c) if !lambda => Some(c),
            _ => None,
        };
        let head = self
            .text(node.start.saturating_sub(24), node.start)
            .trim_end()
            .to_owned();
        if class.is_some() && (head.ends_with("friend") || self.slice(id).starts_with("friend ")) {
            class = None;
            while matches!(self.out.scopes[around as usize].place, Place::Class(_)) {
                around = self.out.scopes[around as usize].up;
            }
        }
        let vars = self.type_params(id);
        let tail = if lambda || invoked || node.is(flag::MACRO) {
            String::new()
        } else {
            self.tail(id, short)
        };
        let words = |w: &str| {
            tail.split(|c: char| c != '_' && !c.is_alphanumeric())
                .any(|t| t == w)
        };
        let equals = tail.rsplit_once('=').map_or("", |t| t.1.trim());
        let before = self.slice(id);
        let before = &before[..before.find('(').unwrap_or(0)];
        let overrides = words("override")
            || words("final")
            || before.contains("virtual ")
            || head.ends_with("virtual");
        let host = invoked
            .then(|| tree.child(id, Role::Decorator))
            .flatten()
            .and_then(|d| tree.child(d, Role::Arg))
            .filter(|a| tree.node(*a).kind == Kind::Name)
            .map(|a| tree.name(a).into());
        let path = if node.is(flag::MACRO) {
            full.as_str().into()
        } else {
            join(&self.out.scopes[around as usize].path, &full)
        };
        let weak = !lambda && !node.is(flag::MACRO) && self.weak_decl(id, short);
        self.unit.functions.push(FnDecl {
            variant: unit::variant(self.tree, &self.parents, id),
            flags: node.flags | if weak { unit::WEAK } else { 0 },
            receiver: match class.is_some() || owner.is_some() {
                true if node.is(flag::STATIC) => Receiver::Class,
                true => Receiver::Object,
                false => Receiver::None,
            },
            outer: self.function,
            ..FnDecl::new(
                short.into(),
                path,
                id,
                (node.start, node.end),
                class.map_or(Owner::None, Owner::Class),
            )
        });
        self.out.functions.push(Func {
            scope: 0,
            vars: vars.clone(),
            params: Vec::new(),
            presets: 0,
            ret: Type::No,
            returns: Vec::new(),
            constant: words("const"),
            moved: tail
                .trim_start()
                .trim_start_matches("const")
                .trim_start()
                .starts_with("&&"),
            overrides,
            deleted: equals.starts_with("delete"),
            special: vars.is_empty() && self.special(id),
            owner: owner.map(Into::into),
            host,
            passed: None,
        });
        if owner.is_none() && !lambda && !invoked {
            // A prototype inside a function declares it for the file.
            let scope = match self.out.scopes[around as usize].place {
                Place::Function(_) => 0,
                // The preprocessor knows no namespace.
                _ if node.is(flag::MACRO) => 0,
                _ => around,
            };
            self.name(scope, short, What::Function(index));
        }
        let up = self.scope;
        self.scope = around;
        self.enter(Place::Function(index), "", false);
        let own = self.scope;
        self.out.functions[index as usize].scope = own;
        for v in &vars {
            self.name(own, v, What::Param);
        }
        let function = self.function.replace(index);
        let blocks = if lambda {
            None
        } else {
            Some(std::mem::take(&mut self.blocks))
        };
        self.blocks.push(HashMap::new());
        for kid in self.kids(id) {
            match tree.node(kid).role {
                Role::Param => self.param(kid, index, node.is(flag::MACRO)),
                Role::Type => {
                    let ty = self.ty(kid);
                    self.out.functions[index as usize].ret = ty;
                }
                Role::Body => {
                    self.block(kid);
                }
                Role::TypeParam => {}
                _ => {
                    self.ex(kid);
                }
            }
        }
        let func = &mut self.out.functions[index as usize];
        if !(matches!(func.ret, Type::Auto)
            || lambda && func.ret == Type::No
            || node.is(flag::MACRO))
        {
            func.returns = Vec::new();
        }
        self.blocks.pop();
        if let Some(blocks) = blocks {
            self.blocks = blocks;
        }
        self.function = function;
        self.scope = up;
        index
    }

    fn param(&mut self, id: NodeId, function: u32, of_macro: bool) {
        let node = *self.tree.node(id);
        let name: Name = self.tree.name(id).into();
        let mut ty = self.ty_of(id);
        if node.is(flag::VARIADIC) {
            ty = Type::Pack(ty.into());
        }
        let preset = self.tree.child(id, Role::Default);
        if let Some(preset) = preset {
            self.ex(preset);
        }
        let var = self.var(ty, Ex::No, true);
        if node.sym != NONE {
            self.blocks.last_mut().unwrap().insert(node.sym, var);
        }
        self.unit.functions[function as usize]
            .params
            .push(ParamDecl {
                variadic: node.is(flag::VARIADIC),
                ..ParamDecl::new(name)
            });
        let func = &mut self.out.functions[function as usize];
        func.params.push(var);
        func.presets += u16::from(preset.is_some() || node.is(flag::VARIADIC) && !of_macro);
    }

    fn declare(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let node = *tree.node(id);
        let ty = self.ty_of(id);
        let targets: Vec<_> = tree.with_role(id, Role::Target).collect();
        let inside = self.function.is_some() && !self.blocks.is_empty();
        let local = node.is(flag::PRIVATE | flag::STATIC) || inside;
        let mut vars = Vec::new();
        for target in &targets {
            let t = *tree.node(*target);
            let var = self.var(ty.clone(), Ex::No, local);
            vars.push(var);
            if t.kind != Kind::Name {
                self.ex(*target);
            } else if node.is(flag::MACRO) {
                self.name(0, tree.name(*target), What::Macro(var));
            } else if inside {
                self.blocks.last_mut().unwrap().insert(t.sym, var);
            } else if bare(tree.name(*target)) {
                let scope = self.scope;
                self.name(scope, tree.name(*target), What::Var(var));
            }
        }
        let mut value = Ex::No;
        for v in tree.with_role(id, Role::Value).collect::<Vec<_>>() {
            let builds = tree.node(v).kind == Kind::Call
                && tree.node(v).is(flag::NEW)
                && !self.slice(v).trim_start_matches("::").starts_with("new");
            value = match builds && ty != Type::No && ty != Type::Auto {
                true => self.call(v, Some(ty.clone())),
                false => self.ex(v),
            };
        }
        for (i, var) in vars.iter().enumerate() {
            self.out.vars[*var as usize].value = match vars.len() {
                1 => value.clone(),
                _ => Ex::Part(value.clone().into(), i as u16),
            };
            if vars.len() > 1 {
                self.out.vars[*var as usize].ty = Type::Auto;
            }
        }
        vars.first().map_or(Ex::No, |v| Ex::Var(*v))
    }

    fn call(&mut self, id: NodeId, built: Option<Type>) -> Ex {
        let tree = self.tree;
        let node = *tree.node(id);
        // `#pragma`, `#error`: said to the compiler.
        if node.is(flag::MACRO) && self.slice(id).starts_with('#') {
            return Ex::No;
        }
        let index = self.unit.calls.len() as u32;
        self.unit.calls.push(CallSite {
            node: id,
            span: (node.start, node.end),
            at: crate::unit::callee_at(tree, id),
            caller: self.function,
            callee: unit::Ex::Unknown,
            args: Arc::new([]),
            new: node.is(flag::NEW),
        });
        self.out.sites.push(Site {
            callee: Ex::No,
            types: Vec::new(),
            args: Vec::new(),
            scope: self.scope,
            builds: node.is(flag::NEW | flag::CONSTRUCTOR),
            heap: self
                .slice(id)
                .trim_start_matches("::")
                .trim_start()
                .starts_with("new")
                && node.is(flag::NEW),
            open: false,
        });
        let (mut callee, mut types, mut args, mut open) = (Ex::No, Vec::new(), Vec::new(), false);
        for kid in self.kids(id) {
            let k = *tree.node(kid);
            match k.role {
                // `new T[n]`
                Role::Callee if node.is(flag::NEW) && k.kind == Kind::Index => {
                    let of = tree.child(kid, Role::Object);
                    for part in self.kids(kid) {
                        let ex = self.ex(part);
                        if Some(part) == of {
                            callee = ex;
                        }
                    }
                }
                Role::Callee => callee = self.ex(kid),
                Role::Type if k.kind == Kind::Type => {
                    types.push(held(self.ty(kid), self.slice(kid)))
                }
                Role::Type => {
                    self.ex(kid);
                    types.push(Type::Number(self.slice(kid).into()));
                }
                _ if k.kind == Kind::NamedArg => {
                    self.ex(kid);
                }
                _ => {
                    open |= k.kind == Kind::Spread;
                    let arg = self.ex(kid);
                    if let Ex::Lambda(f) = arg {
                        self.out.functions[f as usize].passed = Some((index, args.len() as u16));
                    }
                    args.push(arg);
                }
            }
        }
        let inside = self
            .function
            .filter(|f| self.unit.functions[*f as usize].flags & flag::MACRO != 0);
        if self.function.is_none() || inside.is_some() {
            if let Ex::Name(name) = &callee {
                let name = name.clone();
                let args = tree
                    .with_role(id, Role::Arg)
                    .map(|a| self.slice(a).trim().into())
                    .collect();
                self.out.stamps.push(Stamp { name, args, inside });
            }
        }
        if let Some(ty) = built {
            callee = Ex::Type(ty.into());
        }
        let site = &mut self.out.sites[index as usize];
        (site.callee, site.types, site.args, site.open) = (callee, types, args, open);
        Ex::Site(index)
    }

    /// `.`, `->` or `::` in front of the name of a member.
    fn via(&self, id: NodeId, object: NodeId) -> Via {
        let from = self.tree.node(object).end;
        let text = self.text(from, self.tree.node(id).end);
        let text = text.trim_start_matches(|c: char| c == ')' || c.is_whitespace());
        match text.as_bytes() {
            [b'-', b'>', ..] => Via::Arrow,
            [b':', b':', ..] => Via::Scope,
            [b'.', ..] => Via::Dot,
            // The arguments of a template end after its node.
            _ if matches!(self.tree.node(object).kind, Kind::Type) => Via::Scope,
            _ => Via::Unsure,
        }
    }

    /// Reads `id` and all it holds, once.
    fn ex(&mut self, id: NodeId) -> Ex {
        self.depth += 1;
        let out = if self.depth > 3000 || !sci_uast::fuel::burn(1) {
            Ex::No
        } else {
            stacker::maybe_grow(128 * 1024, 1024 * 1024, || self.build(id))
        };
        self.depth -= 1;
        out
    }

    fn sub(&mut self, id: NodeId, role: Role) -> Ex {
        self.tree.child(id, role).map_or(Ex::No, |k| self.ex(k))
    }

    fn build(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let node = *tree.node(id);
        match node.kind {
            Kind::Import => self.import(id),
            Kind::Class => self.class(id),
            Kind::Function => {
                let index = self.function(id);
                return Ex::Lambda(index);
            }
            Kind::Let => return self.declare(id),
            Kind::Block => return self.block(id),
            Kind::Loop => {
                self.blocks.push(HashMap::new());
                if node.op == Op::ForEach {
                    let ty = self.ty_of(id);
                    let iter = self.sub(id, Role::Iter);
                    let targets: Vec<_> = tree.with_role(id, Role::Target).collect();
                    let elem = Ex::Elem(iter.into());
                    for (i, target) in targets.iter().enumerate() {
                        let many = targets.len() > 1;
                        let var = match many {
                            true => {
                                self.var(Type::Auto, Ex::Part(elem.clone().into(), i as u16), true)
                            }
                            false => self.var(ty.clone(), elem.clone(), true),
                        };
                        self.blocks
                            .last_mut()
                            .unwrap()
                            .insert(tree.node(*target).sym, var);
                    }
                    for kid in self.kids(id) {
                        if !matches!(tree.node(kid).role, Role::Type | Role::Iter | Role::Target) {
                            self.ex(kid);
                        }
                    }
                } else {
                    self.all(id);
                }
                self.blocks.pop();
            }
            Kind::Catch => {
                self.blocks.push(HashMap::new());
                let ty = self.ty_of(id);
                for kid in self.kids(id) {
                    match tree.node(kid).role {
                        Role::Type => {}
                        Role::Target => {
                            let var = self.var(ty.clone(), Ex::No, true);
                            self.blocks
                                .last_mut()
                                .unwrap()
                                .insert(tree.node(kid).sym, var);
                        }
                        _ => {
                            self.ex(kid);
                        }
                    }
                }
                self.blocks.pop();
            }
            Kind::If if node.op == Op::Preproc => {
                // `#if` hides nothing from what follows it.
                for kid in self.kids(id) {
                    match tree.node(kid).kind {
                        Kind::Block => self.all(kid),
                        _ => drop(self.ex(kid)),
                    }
                }
            }
            Kind::If => {
                self.blocks.push(HashMap::new());
                let parts: Vec<_> = self
                    .kids(id)
                    .into_iter()
                    .map(|k| (tree.node(k).role, self.ex(k)))
                    .collect();
                self.blocks.pop();
                let values = parts
                    .into_iter()
                    .filter(|p| matches!(p.0, Role::Then | Role::Else));
                return Ex::Either(values.map(|p| p.1).collect());
            }
            Kind::Switch => {
                self.block(id);
            }
            Kind::Return => {
                let value = self.sub(id, Role::Value);
                if let Some(f) = self.function {
                    let returns = &mut self.out.functions[f as usize].returns;
                    if value != Ex::No && returns.len() < 4 {
                        returns.push(value);
                    }
                }
            }
            Kind::Name => {
                let name = tree.name(id);
                return match self.local(node.sym) {
                    Some(var) => Ex::Var(var),
                    None if bare(name) || name.starts_with("operator") => Ex::Name(name.into()),
                    None => Ex::No,
                };
            }
            Kind::This => return Ex::This,
            Kind::Literal => {
                let text = tree.name(id);
                let made = |name: &str| Ex::Made(Arc::new(Parser::new(name).whole()));
                return match node.op {
                    Op::Str if text.ends_with("\"s") => made("std::string"),
                    Op::Str if text.ends_with("\"sv") => made("std::string_view"),
                    // `5_km` is what its operator says.
                    Op::Str if !text.ends_with(['"', '\'']) => Ex::No,
                    Op::Int | Op::Float if text.contains('_') => Ex::No,
                    Op::Float if text.ends_with(['f', 'F']) => made("float"),
                    Op::Float if text.ends_with(['l', 'L']) => made("long double"),
                    Op::Int if text.ends_with(['u', 'U', 'l', 'L']) => {
                        let end = text
                            .trim_start_matches(|c: char| !matches!(c, 'u' | 'U' | 'l' | 'L'))
                            .to_lowercase();
                        made(
                            match (end.contains('u'), end.contains('l'), end.contains("ll")) {
                                (true, false, _) => "unsigned",
                                (true, _, false) => "unsigned long",
                                (true, _, true) => "unsigned long long",
                                (_, _, true) => "long long",
                                _ => "long",
                            },
                        )
                    }
                    Op::Str if text.starts_with(['L', 'U']) => made("const wchar_t*"),
                    Op::Char if text.starts_with(['L', 'U', 'u']) => made("wchar_t"),
                    op => Ex::Lit(op),
                };
            }
            Kind::Template => {
                self.all(id);
                return Ex::Lit(Op::Str);
            }
            Kind::Call => return self.call(id, None),
            Kind::NamedArg | Kind::Spread | Kind::Item => return self.sub(id, Role::Value),
            Kind::Member => {
                let name: Name = tree.name(id).into();
                let Some(object) = tree.child(id, Role::Object) else {
                    return Ex::Global(name);
                };
                let via = self.via(id, object);
                let object = self.ex(object);
                return Ex::Member(object.into(), name, via);
            }
            Kind::Index => {
                let object = self.sub(id, Role::Object);
                let list: Vec<_> = tree.with_role(id, Role::Index).collect();
                let types = list.iter().any(|i| tree.node(*i).kind == Kind::Type);
                if types || self.slice(id).ends_with('>') {
                    let mut out = Vec::new();
                    for i in list {
                        if tree.node(i).kind == Kind::Type {
                            out.push(self.ty(i));
                        } else {
                            self.ex(i);
                            out.push(Type::Number(self.slice(i).into()));
                        }
                    }
                    return Ex::Given(object.into(), out.into());
                }
                let mut index = Ex::No;
                for i in list {
                    index = self.ex(i);
                }
                return Ex::Index(object.into(), index.into());
            }
            Kind::Type => return Ex::Type(self.ty(id).into()),
            Kind::Cast => {
                let ty = self.ty_of(id);
                let value = self.sub(id, Role::Value);
                return match ty {
                    Type::Auto => value,
                    ty => Ex::Made(ty.into()),
                };
            }
            Kind::Composite => {
                let ty = self.ty_of(id);
                for kid in self.kids(id) {
                    if tree.node(kid).role != Role::Type {
                        self.ex(kid);
                    }
                }
                return if ty == Type::No {
                    Ex::No
                } else {
                    Ex::Made(ty.into())
                };
            }
            Kind::Unary => {
                let value = self.sub(id, Role::Value);
                return match node.op {
                    Op::Deref => Ex::Deref(value.into()),
                    Op::Ref => Ex::Ref(value.into()),
                    Op::Not => Ex::Lit(Op::Bool),
                    Op::SizeOf => Ex::Made(Arc::new(Parser::new("size_t").whole())),
                    Op::Neg | Op::Pos | Op::BitNot => value,
                    _ => Ex::No,
                };
            }
            Kind::Binary => {
                let left = self.sub(id, Role::Left);
                let right = self.sub(id, Role::Right);
                return match node.op {
                    Op::Comma => right,
                    Op::And | Op::Or => Ex::Lit(Op::Bool),
                    op => Ex::Binary(op, left.into(), right.into()),
                };
            }
            Kind::Assign => {
                let (mut target, mut given) = (Ex::No, Ex::No);
                for kid in self.kids(id) {
                    let value = self.ex(kid);
                    match tree.node(kid).role {
                        Role::Target => target = value,
                        _ => given = value,
                    }
                }
                // `#define NEW(n) DECLARE(n) = make()` goes on from what it made.
                let writes = self
                    .function
                    .is_some_and(|f| self.unit.functions[f as usize].flags & flag::MACRO != 0);
                return if writes && matches!(target, Ex::Site(_)) {
                    given
                } else {
                    target
                };
            }
            _ => self.all(id),
        }
        Ex::No
    }
}
