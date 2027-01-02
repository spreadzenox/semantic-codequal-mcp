//! Calls, known and unknown.
use super::*;

impl<'t> M<'t> {
    pub fn call(&mut self, f: &V, args: Args) -> Res<V> {
        self.call_at(f, args, false, 0)
    }

    pub(super) fn call_at(&mut self, f: &V, args: Args, discard: bool, site: NodeId) -> Res<V> {
        self.nested(|m| m.call_at_in(f, args, discard, site))
    }

    pub(super) fn call_at_in(&mut self, f: &V, args: Args, discard: bool, site: NodeId) -> Res<V> {
        self.tick(1)?;
        if let V::Sym(id) = f {
            let id = *id;
            let hint = self.world.hint(id);
            if hint.kinds == 0 && (hint.null || hint.truth) {
                if self.look(f)?.is_null() {
                    return self.fail(Fail::Null);
                }
            } else if hint.null && self.look(f)?.is_null() {
                return self.fail(Fail::Null);
            }
            return self.ask(id, args, discard, site);
        }
        match f {
            V::Lib(f) => self.lib(*f, args, site),
            V::Ref(id) => match self.obj(*id).clone() {
                Obj::Closure(c) => self.enter(&c, args),
                Obj::Bound(v, name) => self.method(&v, name, args, discard, site),
                Obj::Partial(f, mut pos, mut named) => {
                    match f {
                        V::Lib(F::ItemGetter) => {
                            let Some(v) = args.pos.first() else { return self.fail(Fail::Type) };
                            let mut out = Vec::new();
                            for key in &pos {
                                out.push(self.index(v, key)?);
                            }
                            return if out.len() == 1 { Ok(out.remove(0)) } else { self.alloc(Obj::Tuple(out)) };
                        }
                        V::Lib(F::MethodCaller) => {
                            let mut args = args;
                            if args.pos.is_empty() {
                                return self.fail(Fail::Type);
                            }
                            let recv = args.pos.remove(0);
                            let Some(V::Str(name)) = pos.first().cloned() else { return self.fail(Fail::Type) };
                            let name = self.names.id(&name);
                            return self.method(&recv, name, args, discard, site);
                        }
                        V::Lib(F::AttrGetter) => {
                            let Some(v) = args.pos.first() else { return self.fail(Fail::Type) };
                            let mut at = v.clone();
                            if let Some(V::Str(names)) = pos.first() {
                                for part in names.split('.') {
                                    let name = self.names.id(part);
                                    at = self.attr(&at, name)?;
                                }
                            }
                            return Ok(at);
                        }
                        _ => {}
                    }
                    pos.extend(args.pos);
                    named.extend(args.named);
                    self.call_at(&f, Args { pos, named }, discard, site)
                }
                _ => self.fail(Fail::Type),
            },
            v => self.fail(if v.is_null() { Fail::Null } else { Fail::Type }),
        }
    }

    pub fn method(&mut self, recv: &V, name: Name, args: Args, discard: bool, site: NodeId) -> Res<V> {
        let text = self.names.text(name);
        let lang = self.r.lang;
        if &*text == "iter" && !args.pos.is_empty() {
            // Not the one of collections, which takes nothing: `bench.iter(|| …)`.
            let V::Sym(id) = recv else { return self.opaque(recv, name, args, site) };
            let callee = self.path(P::Attr(*id, name, 0));
            return self.ask(callee, args, discard, site);
        }
        if lang == Lang::Rust {
            if let Some(v) = self.result_method(recv, &text, &args)? {
                return Ok(v);
            }
        }
        if lang == Lang::Swift {
            if let Some(v) = self.swift_method(recv, &text, &args, site)? {
                return Ok(v);
            }
        }
        if lang == Lang::Kotlin {
            if let Some(v) = self.kotlin_any(recv, &text, &args, site)? {
                return Ok(v);
            }
        }
        // Two unknown values are compared as `==` does where it asks for both.
        if let (true, "equals", [other]) = (crate::jvm::is(lang), &*text, args.pos.as_slice()) {
            if !self.is_null(recv)? {
                return self.jvm_equal(recv, other).map(V::Bool);
            }
        }
        // An `Optional` is its value or null: `users.stream().findFirst().orElse(null)`.
        if let (Lang::Java, V::Sym(_), "orElse" | "orElseGet" | "orElseThrow" | "isPresent" | "ifPresent") = (lang, recv, &*text) {
            let held = if self.is_null(recv)? { V::Null } else { recv.clone() };
            if let Some(v) = self.optional(&held, &text, &args)? {
                return Ok(v);
            }
        }
        if let V::Sym(id) = recv {
            let id = *id;
            if let Some(f) = self.run.attrs.get(&(id, name)).cloned() {
                return self.call_at(&f, args, discard, site);
            }
            if let P::Global(module) | P::Attr(_, module, _) = self.world.node(id) {
                if let Some(f) = library::function(lang, &format!("{}.{text}", self.names.text(module))) {
                    return self.lib(f, args, site);
                }
                if let Some(v) = self.more_function(&format!("{}.{text}", self.names.text(module)), &args, site)? {
                    return Ok(v);
                }
            }
            let hint = self.world.hint(id);
            let is_self = matches!(self.world.node(id), P::Param(0) | P::This);
            if is_self && self.own.contains(&name) && !text.is_empty() && !self.recursive {
                let own = self.names.id("<itself>");
                let callee = self.path(P::Attr(id, own, 0));
                return self.ask(callee, args, discard, site);
            }
            if hint.kinds == 0 {
                let mut k = library::receiver(lang, &text);
                // `xs.find(x => …)`: only a collection takes a function there.
                let asks = matches!(args.pos.first(), Some(V::Ref(f)) if matches!(self.obj(*f), Obj::Closure(_)));
                if k == 0 && asks && !matches!(lang, Lang::Php) && library::method(lang, kind::LIST, &text).is_some() {
                    k = kind::LIST;
                }
                if k != 0 {
                    self.typed(id, k, k)?;
                }
            }
            let c = self.look(recv)?;
            if let V::Sym(id) = c {
                if is_self {
                    if let Some(v) = self.own_method(recv, name, &args)? {
                        return Ok(v);
                    }
                }
                if let Some(v) = self.dictionary(id, &text, &args)? {
                    return Ok(v);
                }
                if hint.kinds == 0 {
                    self.typed(id, kind::OBJ, kind::OBJ)?;
                }
                let callee = self.path(P::Attr(id, name, 0));
                return self.ask(callee, args, discard, site);
            }
            if hint.kinds & kind::OBJ == 0 && !hint.declared && !c.is_null() && self.method_of(hint.kinds, name).is_none() {
                self.typed(id, kind::OBJ, kind::OBJ)?;
            }
        }
        let c = self.look(recv)?;
        if lang == Lang::Java {
            if let Some(v) = self.optional(&c, &text, &args)? {
                return Ok(v);
            }
        }
        if c.is_null() && lang != Lang::Ruby {
            return self.fail(Fail::Null);
        }
        if let Some(v) = self.more_method(&c, &text, &args, site)? {
            return Ok(v);
        }
        if let V::Ref(id) = &c {
            if let Obj::Object(class, fields) = self.obj(*id) {
                if let Some((_, f)) = fields.iter().find(|(n, _)| *n == name) {
                    let f = f.clone();
                    return self.call_at(&f, args, discard, site);
                }
                let class = class.clone();
                if let Some(V::Sym(class)) = class {
                    if let (true, P::Global(named)) = (self.inline, self.world.node(class)) {
                        for p in 0..self.progs.len() {
                            let tree = self.progs[p].tree;
                            let func = self.progs[p].classes.get(&named).and_then(|at| method_in(tree, *at, &text));
                            let Some(func) = func.filter(|f| !tree.node(*f).is(flag::STATIC)) else { continue };
                            let mut all = args;
                            if matches!(tree.lang, Lang::Python) {
                                all.pos.insert(0, c.clone());
                            }
                            let scope = Scope::new(None, true);
                            return self.enter(&Closure { prog: p as u8, node: func, scope, this: Some(c) }, all);
                        }
                    }
                    let callee = self.path(P::Attr(class, name, 0));
                    let mut all = args;
                    all.pos.insert(0, c);
                    return self.ask(callee, all, discard, site);
                }
            }
        }
        if let V::Lib(f) = &c {
            // `Hash.new(0)`
            if &*text == "new" && lang == Lang::Ruby {
                return self.lib(*f, args, site);
            }
            let f = self.attr(&c, name)?;
            return self.call_at(&f, args, discard, site);
        }
        if lang == Lang::Ruby && self.kind(&c) == kind::OBJ && &*text == "call" {
            return self.call_at(&c, args, discard, site);
        }
        if let Some(f) = self.method_of(self.kind(&c), name) {
            let mut all = args;
            // Rust closures and iterators borrow; the receiver itself keeps its path.
            all.pos.insert(0, recv.clone());
            return self.lib(f, all, site);
        }
        let k = self.kind(&c);
        if k & (kind::NUM | kind::STR | kind::BYTES) != 0 || c.is_null() {
            if c.is_null() {
                return self.fail(Fail::Null);
            }
            // A pure function of an immutable value: unknown, but the same for both.
            let known = library::method(lang, kind::STR | kind::LIST | kind::MAP | kind::SET, &text).is_some();
            if !self.typed_lang() && (known || lang == Lang::Python && !PY_STR.contains(&&*text)) {
                return self.fail(Fail::Null);
            }
            let callee = self.global(&format!("value.{text}"));
            let mut all = args;
            all.pos.insert(0, c);
            return self.ask(callee, all, false, site);
        }
        if lang == Lang::Python || self.kind(&c) == kind::OBJ && !self.typed_lang() {
            return self.fail(Fail::Null);
        }
        self.opaque(&c, name, args, site)
    }

    /// `get`, `has`… on an unknown object agree with `x[k]` and `k in x`.
    pub(super) fn dictionary(&mut self, id: PathId, name: &str, args: &Args) -> Res<Option<V>> {
        let get = matches!(name, "get") && matches!(args.pos.len(), 1 | 2) && args.named.is_empty();
        let has = matches!(name, "has" | "contains_key" | "has_key?" | "key?" | "ContainsKey");
        if !get && !has {
            return Ok(None);
        }
        if get && !matches!(self.look(&args.pos[0])?, V::Str(_)) {
            return Ok(None);
        }
        let Some(key) = args.pos.first() else { return Ok(None) };
        let mut text = String::new();
        self.canon(key, &mut text, 0)?;
        let found = self.exists(id, hash_str(&text));
        if has {
            return Ok(Some(V::Bool(found)));
        }
        if found {
            return self.index(&V::Sym(id), key).map(Some);
        }
        Ok(Some(args.pos.get(1).cloned().unwrap_or(V::Null)))
    }

    fn nearest(&self) -> Vec<usize> {
        let mut all: Vec<usize> = (0..self.progs.len()).collect();
        all.sort_by_key(|p| *p != self.current as usize);
        all
    }

    /// A method of the same class, run in place when functions are inlined.
    pub(super) fn own_method(&mut self, recv: &V, name: Name, args: &Args) -> Res<Option<V>> {
        for p in self.nearest() {
            let Some(func) = self.progs[p].methods.get(&name).copied() else { continue };
            let tree = self.progs[p].tree;
            if tree.child(func, Role::Body).is_none() {
                continue;
            }
            if !self.inline {
                self.run.local_call = true;
                return Ok(None);
            }
            let node = *tree.node(func);
            let is_static = node.is(flag::STATIC);
            let mut all = args.clone();
            let first_is_self = matches!(tree.lang, Lang::Python | Lang::Rust | Lang::Go);
            if first_is_self && !is_static {
                all.pos.insert(0, recv.clone());
            } else if first_is_self {
                return Ok(None);
            }
            let scope = Scope::new(None, true);
            let c = Closure { prog: p as u8, node: func, scope, this: Some(recv.clone()) };
            return self.enter(&c, all).map(Some);
        }
        Ok(None)
    }

    /// The definition a call surely lands on, where a file holds several
    /// of that name and the types around the call say which one: its own
    /// file first, then the other function's.
    pub(super) fn settled(&self, fr: &Frame, call: NodeId) -> Option<(u8, NodeId)> {
        let tree = self.progs[fr.prog as usize].tree;
        let parts = {
            let defs = &self.progs[fr.prog as usize].defs;
            crate::dispatch::parts_of(tree, fr.func, defs, call)?
        };
        let enclosing = enclosing_class(tree, fr.func).map(|c| crate::dispatch::base_ty(tree.name(c)));
        for p in self.nearest() {
            if p >= 2 && p != fr.prog as usize {
                continue;
            }
            let defs = &self.progs[p].defs;
            if defs.count(&parts.name) <= 1 {
                continue;
            }
            if let Some(node) = crate::dispatch::resolve_parts(defs, &parts, enclosing.as_deref()) {
                if p == fr.prog as usize && node == fr.func {
                    continue;
                }
                return Some((p as u8, node));
            }
        }
        None
    }

    /// `T(…)` where the file says what the constructor does. Only when the
    /// functions of the file are run in place.
    pub(super) fn construct(&mut self, id: PathId, args: &Args) -> Res<Option<V>> {
        if let Some(v) = self.more_function(&self.type_name(id), args, 0)? {
            return Ok(Some(v));
        }
        let P::Global(name) = self.world.node(id) else { return Ok(None) };
        for p in self.nearest() {
            let Some(class) = self.progs[p].classes.get(&name).copied() else { continue };
            let tree = self.progs[p].tree;
            let make = match tree.lang {
                Lang::Python => "__init__",
                Lang::Php => "__construct",
                Lang::Swift => "init",
                _ => "constructor",
            };
            let Some(func) = method_in(tree, class, make) else { return Ok(None) };
            if tree.child(class, Role::Base).is_some() || tree.child(class, Role::Decorator).is_some() {
                return Ok(None);
            }
            if !self.inline {
                self.run.local_call = true;
                return Ok(None);
            }
            let object = self.alloc(Obj::Object(Some(V::Sym(id)), vec![]))?;
            let mut all = args.clone();
            if tree.lang == Lang::Python {
                all.pos.insert(0, object.clone());
            }
            let scope = Scope::new(None, true);
            self.enter(&Closure { prog: p as u8, node: func, scope, this: Some(object.clone()) }, all)?;
            return Ok(Some(object));
        }
        Ok(None)
    }

    pub fn enter(&mut self, c: &Closure, args: Args) -> Res<V> {
        if self.run.depth >= self.limits.depth {
            return Err(Stop::Limit("depth of calls"));
        }
        self.run.depth += 1;
        let rules = std::mem::replace(&mut self.r, self.progs[c.prog as usize].rules);
        let out = stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || self.body(c, args));
        self.r = rules;
        self.run.depth -= 1;
        out
    }

    pub(super) fn body(&mut self, c: &Closure, args: Args) -> Res<V> {
        self.entered.insert((c.prog, c.node));
        let scope = Scope::new(Some(c.scope.clone()), true);
        let mut fr = self.frame(c.prog, c.node, scope, c.this.clone());
        self.params(&mut fr, c.node, args)?;
        self.run_body(fr)
    }

    pub(super) fn run_body(&mut self, fr: Frame) -> Res<V> {
        let before = std::mem::replace(&mut self.current, fr.prog);
        let out = self.run_frame(fr);
        self.current = before;
        out
    }

    fn run_frame(&mut self, mut fr: Frame) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let Some(body) = tree.child(fr.func, Role::Body) else {
            return Err(Stop::Unsupported("function without a body".into()));
        };
        let block = self.progs[fr.prog as usize].blocks.contains(&fr.func);
        let generator = self.progs[fr.prog as usize].is_generator(fr.func);
        if generator {
            // Run at once, into a buffer. The order of effects between producer
            // and consumer is lost; both functions lose it the same way.
            fr.yields = Some(VecDeque::new());
            let end = self.exec(&mut fr, body);
            let mut items = fr.yields.take().unwrap_or_default();
            let cut = match end {
                Ok(_) | Err(Stop::Jump(_)) => false,
                Err(Stop::Limit(_)) if items.len() >= YIELDS => true,
                Err(Stop::Raise(r)) => {
                    let exc = self.alloc(Obj::Exc(r.ty, vec![]))?;
                    items.push_back(exc);
                    false
                }
                Err(e) => return Err(e),
            };
            return self.alloc(Obj::Iter(Iter::Buf(items, cut)));
        }
        match self.exec(&mut fr, body) {
            Ok(Flow::Return(v)) => Ok(v),
            // `break` in a block stops the call that was given the block.
            Ok(Flow::Break(l)) if block => Err(Stop::Jump(Box::new(Flow::Break(l)))),
            Ok(Flow::Next(v)) if self.r.lang == Lang::Ruby => Ok(v),
            Ok(_) if self.r.overflow == Overflow::Double => Ok(V::Undef),
            Ok(_) => Ok(V::Null),
            Err(Stop::Jump(flow)) => match *flow {
                Flow::Return(v) => Ok(v),
                Flow::Next(v) => Ok(v),
                flow if block => Err(Stop::Jump(Box::new(flow))),
                Flow::Leave(v) => Ok(v),
                _ => Ok(V::Null),
            },
            Err(e) => Err(e),
        }
    }

    /// Run one of the two functions, its parameters already matched. `None`
    /// takes the default of the declaration.
    pub fn start(&mut self, prog: u8, values: Vec<(NodeId, Option<V>)>) -> Res<V> {
        self.r = self.progs[prog as usize].rules;
        let tree = self.progs[prog as usize].tree;
        let func = self.progs[prog as usize].root;
        self.entered.insert((prog, func));
        let scope = Scope::new(None, true);
        let mut fr = self.frame(prog, func, scope, None);
        if prog == 0 {
            self.extra.clone().into_iter().for_each(|(name, v)| fr.scope.declare(name, v));
        }
        let mut lent = Vec::new();
        for (param, value) in values {
            if let (Some(V::Sym(path)), true) = (&value, by_reference(tree, param)) {
                lent.push((self.sym(prog, param), *path));
            }
            let value = match value {
                Some(v) => v,
                None => match tree.child(param, Role::Default) {
                    Some(d) => self.eval(&mut fr, d)?,
                    None if tree.node(param).op == Op::MapOf => self.alloc(Obj::Map(vec![], None))?,
                    None => self.alloc(Obj::Tuple(vec![]))?,
                },
            };
            match tree.child(param, Role::Pattern) {
                Some(pattern) => self.assign(&mut fr, pattern, value, true)?,
                None => {
                    let name = self.sym(prog, param);
                    fr.scope.declare(name, value);
                }
            }
        }
        let scope = fr.scope.clone();
        let out = self.run_body(fr);
        // What was put in place of an argument is there for the caller.
        for (name, path) in lent {
            let now = scope.get(name).filter(|v| !matches!(v, V::Sym(p) if *p == path));
            let own = |v: &V| matches!(v, V::Ref(id) if self.run.heap[*id as usize].origin == Some(path));
            if let Some(v) = now.filter(|v| !own(v)) {
                self.wrote(path, &v)?;
            }
        }
        out
    }

    /// Scalars the world decided in this run, to show a counterexample.
    /// Only what hangs from a parameter is an input: a local the world
    /// invented on the way is not one.
    pub fn decided(&self) -> Vec<(PathId, V)> {
        let mut out: Vec<(PathId, V)> = self
            .run
            .made
            .iter()
            .filter(|(p, v)| {
                !matches!(v, V::Sym(_))
                    && !matches!(self.world.node(**p), P::Param(_) | P::Elem(..) | P::Field(..))
                    && self.param_rooted(**p)
            })
            .map(|(p, v)| (*p, v.clone()))
            .collect();
        out.sort_by_key(|(p, _)| *p);
        out
    }

    /// Whether the path hangs from a parameter or the receiver.
    fn param_rooted(&self, mut p: PathId) -> bool {
        loop {
            match self.world.node(p) {
                P::Param(_) | P::This => return true,
                P::Attr(id, ..) | P::Item(id, ..) | P::Elem(id, _) | P::Field(id, _) | P::Key(id, _) | P::Call(id, ..) => p = id,
                _ => return false,
            }
        }
    }

    pub(super) fn params(&mut self, fr: &mut Frame, func: NodeId, args: Args) -> Res<()> {
        let tree = self.progs[fr.prog as usize].tree;
        if tree.lang == Lang::Swift {
            return self.swift_params(fr, func, args);
        }
        let mut pos = args.pos.into_iter().peekable();
        let mut named = args.named;
        let params: Vec<NodeId> = tree.with_role(func, Role::Param).collect();
        let lambda = tree.node(func).is(flag::LAMBDA);
        // A block with several parameters unpacks a single tuple (Ruby).
        if self.r.lang == Lang::Ruby && lambda && params.len() > 1 && pos.len() == 1 {
            if let Some(V::Ref(id)) = pos.peek() {
                if let Obj::Tuple(v) | Obj::List(v) = self.obj(*id) {
                    pos = v.clone().into_iter().peekable();
                }
            }
        }
        for param in params {
            let node = *tree.node(param);
            let name = self.sym(fr.prog, param);
            let text = tree.name(param);
            if matches!(text, "*" | "/") {
                continue;
            }
            let value = if node.is(flag::VARIADIC) {
                if node.op == Op::MapOf {
                    let rest = std::mem::take(&mut named);
                    let items = rest.into_iter().map(|(n, v)| (V::Str(self.names.text(n)), v)).collect();
                    self.alloc(Obj::Map(items, None))?
                } else {
                    let rest: Vec<V> = pos.by_ref().collect();
                    if self.r.lang == Lang::Python { self.alloc(Obj::Tuple(rest))? } else { self.list(rest)? }
                }
            } else if let Some(v) = pos.next() {
                v
            } else if let Some(i) = named.iter().position(|(n, _)| *n == name) {
                named.remove(i).1
            } else if let Some(default) = tree.child(param, Role::Default) {
                // Defaults see the module, not the caller.
                self.eval(fr, default)?
            } else if self.r.overflow == Overflow::Double || lambda && self.r.lang == Lang::Ruby {
                V::Undef
            } else {
                return self.fail(Fail::Type);
            };
            match tree.child(param, Role::Pattern) {
                Some(pattern) => self.assign(fr, pattern, value, true)?,
                None => fr.scope.declare(name, value),
            }
        }
        let strict = matches!(self.r.lang, Lang::Python) || self.r.lang == Lang::Ruby && !lambda;
        if strict && (pos.next().is_some() || !named.is_empty()) {
            return self.fail(Fail::Type);
        }
        Ok(())
    }

    pub fn sym(&mut self, prog: u8, id: NodeId) -> Name {
        self.progs[prog as usize].sym(id, &mut self.names)
    }
}

/// `ref T x` in C#, `T &x` in C++, `x: &mut T` in Rust.
fn by_reference(tree: &Tree, param: NodeId) -> bool {
    let ty = tree.child(param, Role::Type).map_or("", |t| tree.name(t));
    match tree.lang {
        Lang::CSharp | Lang::Swift => tree.node(param).op == Op::RefMut,
        Lang::Cpp => ty.ends_with('&') && !ty.ends_with("&&") && !ty.starts_with("const"),
        Lang::Rust => ty.starts_with("&mut"),
        _ => false,
    }
}
