//! Statements.
use super::*;

impl<'t> M<'t> {
    pub(super) fn block(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        let tree = self.progs[fr.prog as usize].tree;
        let scoped = self.r.block_scope;
        let outer = fr.scope.clone();
        if scoped {
            fr.scope = Scope::new(Some(outer.clone()), false);
        }
        if let Some(turns) = self.turns.get(&n).filter(|_| fr.prog == 0).cloned() {
            let mut out = Ok(Flow::Next(V::Null));
            for turn in turns.iter() {
                out = match *turn {
                    Turn::Own(child) => self.exec(fr, child),
                    Turn::Other(child) => self.there(fr, |m, fr| m.exec(fr, child)),
                };
                if !matches!(out, Ok(Flow::Next(_))) {
                    break;
                }
            }
            fr.scope = outer;
            return out;
        }
        let mut deferred: Vec<NodeId> = Vec::new();
        let mut out = Ok(Flow::Next(V::Null));
        for child in tree.children(n) {
            if tree.node(child).kind == Kind::Defer {
                deferred.extend(tree.child(child, Role::Value));
                continue;
            }
            if self.r.lang == Lang::Swift && tree.node(child).kind == Kind::Literal && tree.node(n).size > tree.node(child).size + 1 {
                self.stands_alone(fr, child)?;
            }
            out = self.exec(fr, child);
            if !matches!(out, Ok(Flow::Next(_))) {
                break;
            }
        }
        // ponytail: `defer` runs when its block ends, not its function. Move to the frame if Go code needs it.
        for call in deferred.into_iter().rev() {
            self.exec(fr, call)?;
        }
        fr.scope = outer;
        out
    }

    /// `validate { "ab|"; $0.inputs[0]; "ab|" }`: in Swift the braces may gather
    /// what each statement gives, and a value alone is not there for nothing.
    fn stands_alone(&mut self, fr: &Frame, n: NodeId) -> Res<()> {
        let (v, mut text) = (self.literal(fr.prog, n)?, String::from("gives "));
        self.canon_in(&v, &mut text, 0)?;
        self.run.events.push(text);
        Ok(())
    }

    /// Run a part of the second function in the middle of the first one: the
    /// third program is the second under the names of the first.
    pub(super) fn there<T>(&mut self, fr: &mut Frame, run: impl FnOnce(&mut Self, &mut Frame) -> T) -> T {
        let before = (fr.prog, fr.func);
        (fr.prog, fr.func) = (2, self.progs[2].root);
        let out = run(self, fr);
        (fr.prog, fr.func) = before;
        out
    }

    pub fn exec(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || self.exec_node(fr, n))
    }

    pub(super) fn exec_node(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        self.tick(1)?;
        self.seen(fr.prog, n);
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        let label = |m: &mut Self| if node.sym == NONE { NONE } else { m.names.id(tree.text(node.sym)) };
        match node.kind {
            Kind::Block | Kind::Module => self.block(fr, n),
            Kind::Let | Kind::Assign => self.exec_assign(fr, n).map(|()| Flow::Next(V::Null)),
            Kind::If => {
                let Some(cond) = tree.child(n, Role::Cond) else { return Ok(Flow::Next(V::Null)) };
                let outer = fr.scope.clone();
                // What `if let` names is for its block, what `guard let` names for what follows.
                if tree.lang == Lang::Swift && tree.node(cond).op != Op::Not {
                    fr.scope = Scope::new(Some(outer.clone()), false);
                }
                let v = self.eval(fr, cond)?;
                let yes = self.truthy(&v)?;
                self.sides.insert((fr.prog, n, yes));
                let out = match tree.child(n, if yes { Role::Then } else { Role::Else }) {
                    Some(branch) => self.exec(fr, branch),
                    None => Ok(Flow::Next(V::Null)),
                };
                fr.scope = outer;
                out
            }
            Kind::Loop => self.exec_loop(fr, n),
            Kind::Switch => self.exec_switch(fr, n),
            Kind::Try => self.exec_try(fr, n),
            Kind::Return => {
                let mut values = Vec::new();
                for v in tree.with_role(n, Role::Value) {
                    values.push(self.eval(fr, v)?);
                }
                // The last value of a block is a `Return` that starts where its value does.
                let written = match tree.lang {
                    Lang::Kotlin => self.leaves(tree, fr.func, n)?,
                    _ => tree.child(n, Role::Value).is_none_or(|v| tree.node(v).start != node.start),
                };
                if written && self.progs[fr.prog as usize].blocks.contains(&fr.func) {
                    let v = if values.is_empty() { V::Null } else { values.remove(0) };
                    return Err(Stop::Jump(Box::new(Flow::Leave(v))));
                }
                Ok(Flow::Return(match values.len() {
                    0 if self.r.overflow == Overflow::Double => V::Undef,
                    0 => V::Null,
                    1 => values.remove(0),
                    _ => self.alloc(Obj::Tuple(values))?,
                }))
            }
            Kind::Break => {
                // `yield x`, which leaves the blocks up to its `switch`.
                if let Some(value) = tree.child(n, Role::Value).filter(|_| tree.lang == Lang::Java) {
                    self.yielded = Some(self.eval(fr, value)?);
                    return Ok(Flow::Break(self.names.id("<yield>")));
                }
                let l = label(self);
                Ok(Flow::Break(l))
            }
            Kind::Continue => {
                let l = label(self);
                Ok(Flow::Continue(l))
            }
            Kind::Throw => {
                let Some(value) = tree.child(n, Role::Value) else {
                    return Err(match fr.raised.clone() {
                        Some(r) => Stop::Raise(r),
                        None => Stop::Unsupported("raise outside a handler".into()),
                    });
                };
                // `throw E.a(b)`: what makes the error never fails.
                let raised = if tree.lang == Lang::Swift { std::mem::take(&mut self.world.raised) } else { Vec::new() };
                let v = self.eval(fr, value);
                self.world.raised.extend(raised);
                let v = v?;
                let made = match v {
                    V::Sym(id) if tree.lang == Lang::Swift => Some(self.swift_thrown(id)).filter(|ty| ty != "Error"),
                    _ => None,
                };
                if let Some(ty) = made {
                    return Err(Stop::Raise(Raise { ty: ty.into(), value: v, domain: false }));
                }
                let ty: Rc<str> = match self.look(&v)? {
                    V::Ref(id) => match self.obj(id) {
                        Obj::Exc(ty, _) => ty.clone(),
                        _ => "Exception".into(),
                    },
                    V::Sym(id) if tree.lang == Lang::Swift => self.swift_thrown(id).into(),
                    V::Sym(id) => match self.world.node(id) {
                        P::Exc(n) => self.names.text(n),
                        P::Call(callee, ..) => self.type_name(callee),
                        P::Global(_) | P::Attr(..) => self.type_name(id),
                        _ => "Exception".into(),
                    },
                    _ => "Exception".into(),
                };
                Err(Stop::Raise(Raise { ty, value: v, domain: false }))
            }
            Kind::With => {
                let mut open = Vec::new();
                for item in tree.with_role(n, Role::Item) {
                    let Some(value) = tree.child(item, Role::Value) else { continue };
                    let v = self.eval(fr, value)?;
                    let mut text = String::new();
                    self.canon(&v, &mut text, 0)?;
                    self.run.events.push(format!("enter {text}"));
                    open.push(text);
                    if let Some(target) = tree.child(item, Role::Target) {
                        let inner = match self.look(&v)? {
                            V::Sym(id) if self.r.lang == Lang::Python => {
                                let enter = self.names.id("__enter__");
                                V::Sym(self.path(P::Attr(id, enter, 0)))
                            }
                            _ => v,
                        };
                        self.assign(fr, target, inner, true)?;
                    }
                }
                let out = match tree.child(n, Role::Body) {
                    Some(body) => self.exec(fr, body),
                    None => Ok(Flow::Next(V::Null)),
                };
                for text in open.into_iter().rev() {
                    self.run.events.push(format!("exit {text}"));
                }
                out
            }
            Kind::Assert if tree.name(n) == "debug_assert" => Ok(Flow::Next(V::Null)),
            Kind::Assert => {
                let Some(cond) = tree.child(n, Role::Cond) else { return Ok(Flow::Next(V::Null)) };
                let v = self.eval(fr, cond)?;
                let ok = self.truthy(&v)?;
                self.sides.insert((fr.prog, n, ok));
                if ok { Ok(Flow::Next(V::Null)) } else { self.fail(Fail::Assert) }
            }
            Kind::Delete => {
                for target in tree.with_role(n, Role::Value) {
                    self.delete(fr, target)?;
                }
                Ok(Flow::Next(V::Null))
            }
            Kind::ScopeDecl => {
                // `global` when no enclosing function has the name.
                for child in tree.children(n) {
                    // PHP `use ($copy, &$shared)`
                    let shared = tree.child(child, Role::Value);
                    if node.op == Op::Using && shared.is_none() {
                        let name = self.sym(fr.prog, child);
                        if let Some(v) = fr.scope.get(name) {
                            fr.scope.declare(name, v);
                        }
                        continue;
                    }
                    let name = self.sym(fr.prog, shared.unwrap_or(child));
                    let mut at = fr.scope.clone();
                    while let (false, Some(parent)) = (at.function, at.parent.clone()) {
                        at = parent;
                    }
                    let enclosing = at.parent.as_ref().is_some_and(|p| p.get(name).is_some());
                    at.outer.borrow_mut().push((name, !enclosing));
                }
                Ok(Flow::Next(V::Null))
            }
            Kind::Function => {
                let v = {
                    let c = Closure { prog: fr.prog, node: n, scope: fr.scope.clone(), this: fr.this.clone() };
                    self.alloc(Obj::Closure(c))?
                };
                if node.sym != NONE {
                    let name = self.sym(fr.prog, n);
                    fr.scope.declare(name, v.clone());
                }
                Ok(Flow::Next(v))
            }
            Kind::Class => Err(Stop::Unsupported("local class".into())),
            Kind::Import => Ok(Flow::Next(V::Null)),
            Kind::Call => self.eval_call(fr, n, true).map(Flow::Next),
            Kind::Binary if matches!(node.op, Op::And | Op::Or | Op::Nullish) && !(fr.prog == 0 && self.holes.contains_key(&n)) => self.either(fr, n),
            Kind::Binary if node.op == Op::Shl && self.r.lang == Lang::Cpp => self.stream(fr, n).map(Flow::Next),
            Kind::Literal if node.role == Role::Child => Ok(Flow::Next(self.literal(fr.prog, n)?)),
            Kind::Spawn => {
                // ponytail: runs at once; two functions that differ only by a race look the same.
                self.run.events.push("spawn".into());
                match tree.child(n, Role::Value).or_else(|| tree.child(n, Role::Body)) {
                    Some(call) => self.exec(fr, call),
                    None => Ok(Flow::Next(V::Null)),
                }
            }
            Kind::Label => {
                let name = self.sym(fr.prog, n);
                self.run.label = Some(name);
                let out = match tree.child(n, Role::Body) {
                    Some(body) => self.exec(fr, body)?,
                    None => Flow::Next(V::Null),
                };
                self.run.label = None;
                Ok(if matches!(out, Flow::Break(l) if l == name) { Flow::Next(V::Null) } else { out })
            }
            Kind::Goto if tree.name(n) == "fallthrough" => {
                let l = label(self);
                Ok(Flow::Break(l))
            }
            Kind::Defer | Kind::Goto => {
                Err(Stop::Unsupported(node.kind.word().into()))
            }
            Kind::Unary if node.op == Op::Await && node.role == Role::Child => {
                match tree.child(n, Role::Value) {
                    Some(inner) => self.exec(fr, inner),
                    None => Ok(Flow::Next(V::Null)),
                }
            }
            _ => self.eval(fr, n).map(Flow::Next),
        }
    }

    pub(super) fn delete(&mut self, fr: &mut Frame, target: NodeId) -> Res<()> {
        let tree = self.progs[fr.prog as usize].tree;
        match tree.node(target).kind {
            Kind::Index => {
                let (Some(o), Some(k)) = (tree.child(target, Role::Object), tree.child(target, Role::Index)) else {
                    return Ok(());
                };
                let (o, k) = (self.eval(fr, o)?, self.eval(fr, k)?);
                let c = self.need(&o, kind::SEQ | kind::OBJ, kind::MAP)?;
                if let V::Sym(id) = c {
                    let mut text = String::new();
                    self.canon(&k, &mut text, 0)?;
                    self.run.events.push(format!("delete {:x}[{text}]", self.world.hash(id)));
                    return Ok(());
                }
                if self.kind(&c) == kind::MAP && self.r.lang == Lang::Python && !self.contains(&c, &k)? {
                    return self.fail(Fail::Key);
                }
                let f = if self.kind(&c) == kind::LIST { F::RemoveAt } else { F::Delete };
                if let V::Ref(s) = self.look(&k)? {
                    if matches!(self.obj(s), Obj::Slice(..)) {
                        let empty = self.list(vec![])?;
                        return self.set_index(&c, &k, empty);
                    }
                }
                self.lib(f, Args::of(vec![c, k]), 0).map(|_| ())
            }
            Kind::Name => {
                let name = self.sym(fr.prog, target);
                fr.scope.vars.borrow_mut().retain(|(n, _)| *n != name);
                Ok(())
            }
            Kind::Member => {
                let Some(o) = tree.child(target, Role::Object) else { return Ok(()) };
                let o = self.eval(fr, o)?;
                let name = tree.name(target);
                let mut text = String::new();
                self.canon(&o, &mut text, 0)?;
                self.run.events.push(format!("delete {text}.{name}"));
                Ok(())
            }
            _ => Err(Stop::Unsupported("delete".into())),
        }
    }

    /// `ready && send();`: the second one is a statement under a condition.
    fn either(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        let tree = self.progs[fr.prog as usize].tree;
        let (Some(l), Some(r)) = (tree.child(n, Role::Left), tree.child(n, Role::Right)) else {
            return self.fail(Fail::Type);
        };
        let a = self.eval(fr, l)?;
        let stop = match tree.node(n).op {
            Op::And => !self.truthy(&a)?,
            Op::Or => self.truthy(&a)?,
            _ => !self.null_test(&a)?,
        };
        self.sides.insert((fr.prog, n, stop));
        if stop {
            return Ok(Flow::Next(a));
        }
        if fr.prog == 0 && self.holes.contains_key(&r) {
            return self.eval(fr, r).map(Flow::Next);
        }
        self.exec(fr, r)
    }

    /// `out << a << b;` in C++: what is written to a stream nobody knows is an
    /// effect, like the arguments of a call whose answer is not used.
    fn stream(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let (mut out, mut written) = (n, Vec::new());
        while tree.node(out).kind == Kind::Binary && tree.node(out).op == Op::Shl && !(fr.prog == 0 && self.holes.contains_key(&out)) {
            let (Some(left), Some(right)) = (tree.child(out, Role::Left), tree.child(out, Role::Right)) else { break };
            written.push(right);
            out = left;
        }
        let mut out = self.eval(fr, out)?;
        let mut values = vec![out.clone()];
        for right in written.into_iter().rev() {
            values.push(self.eval(fr, right)?);
        }
        if matches!(out, V::Sym(_)) {
            let callee = self.global(Op::Shl.word());
            return self.ask(callee, Args::of(values), true, n);
        }
        for v in &values[1..] {
            out = self.binary(Op::Shl, &out, v)?;
        }
        Ok(out)
    }

    pub(super) fn exec_assign(&mut self, fr: &mut Frame, n: NodeId) -> Res<()> {
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        let targets: Vec<NodeId> = tree.with_role(n, Role::Target).collect();
        let values: Vec<NodeId> = tree.with_role(n, Role::Value).collect();
        // Python annotations are not declarations of a new variable.
        let declare = node.kind == Kind::Let && !self.r.assign_local;
        if node.op != Op::None {
            let (Some(target), Some(value)) = (targets.first(), values.first()) else { return Ok(()) };
            let counted = tree.child(*target, Role::Value).filter(|_| tree.node(*target).op == Op::Deref && tree.lang == Lang::Rust);
            let old = match counted {
                Some(inner) => match self.entry(fr, inner, true)? {
                    Some((map, key)) => self.index(&map, &key)?,
                    None => self.eval(fr, *target)?,
                },
                None => self.eval(fr, *target)?,
            };
            if matches!(node.op, Op::And | Op::Or | Op::Nullish) {
                let keep = match node.op {
                    Op::And => !self.truthy(&old)?,
                    Op::Or => self.truthy(&old)?,
                    _ => !self.null_test(&old)?,
                };
                self.sides.insert((fr.prog, n, keep));
                if keep {
                    return Ok(());
                }
                let v = self.eval(fr, *value)?;
                return self.assign(fr, *target, v, false);
            }
            let v = self.eval(fr, *value)?;
            self.real(fr, n);
            let c = self.look(&old)?;
            // `xs += ys` changes the list itself.
            if self.kind(&c) & (kind::LIST | kind::SET) != 0 && self.r.lang == Lang::Python {
                let f = match (self.kind(&c), node.op) {
                    (kind::LIST, Op::Add) => Some(F::Extend),
                    (kind::SET, Op::BitOr) => Some(F::Update),
                    _ => None,
                };
                if let Some(f) = f {
                    self.lib(f, Args::of(vec![old, v]), n)?;
                    return Ok(());
                }
            }
            if self.kind(&c) & (kind::LIST | kind::SET | kind::MAP) != 0 && self.r.lang == Lang::Kotlin {
                if self.kotlin_grows(tree, fr.func, *target, node.op, &c, &v, n)? {
                    return Ok(());
                }
                if let Some(new) = self.kotlin_operator(node.op, &c, &v)? {
                    return self.assign(fr, *target, new, false);
                }
            }
            let before = self.before();
            let v = self.binary(node.op, &old, &v)?;
            if tree.lang == Lang::Swift {
                self.in_place(before);
            }
            return self.assign(fr, *target, v, false);
        }
        match values.len() {
            0 => {
                let ty = tree.child(n, Role::Type).map_or("", |t| tree.name(t));
                let hint = self.progs[fr.prog as usize].ty(ty).hint;
                if tree.lang == Lang::Python {
                    return Ok(());
                }
                for t in &targets {
                    let zero = match (tree.lang, hint.kinds) {
                        (Lang::Go | Lang::Cpp | Lang::CSharp | Lang::Java, k) if k & kind::INT != 0 => V::Int(0),
                        (Lang::Go | Lang::CSharp | Lang::Java, kind::BOOL) => V::Bool(false),
                        (Lang::Swift, _) if ty.ends_with('?') => V::Null,
                        (Lang::Go | Lang::Cpp, kind::STR) => V::str(""),
                        (Lang::Go | Lang::Cpp, kind::LIST) => self.list(vec![])?,
                        (Lang::Cpp, kind::MAP) => self.alloc(Obj::Map(vec![], None))?,
                        (Lang::Cpp, kind::SET) => self.alloc(Obj::Set(vec![]))?,
                        (Lang::Go, kind::OBJ) if zero_struct(ty) => {
                            let class = V::Sym(self.global(ty));
                            self.alloc(Obj::Object(Some(class), vec![]))?
                        }
                        (Lang::C | Lang::Cpp, 0 | kind::OBJ) if !ty.is_empty() && !ty.contains(['*', '&', '[']) => self.unvalued(ty),
                        _ => V::Undef,
                    };
                    self.assign(fr, *t, zero, true)?;
                    if matches!(tree.lang, Lang::C | Lang::Cpp) && tree.node(*t).kind == Kind::Name {
                        let name = self.sym(fr.prog, *t);
                        self.run.blank.insert(name, ty.into());
                    }
                }
                Ok(())
            }
            1 if tree.lang == Lang::Go && targets.len() == 2 && matches!(tree.node(values[0]).kind, Kind::Index | Kind::Cast) => {
                // `v, ok := m[k]`, `v, ok := x.(T)`
                let of = values[0];
                let (v, ok) = if tree.node(of).kind == Kind::Index {
                    let (Some(o), Some(i)) = (tree.child(of, Role::Object), tree.child(of, Role::Index)) else { return Ok(()) };
                    let (o, i) = (self.eval(fr, o)?, self.eval(fr, i)?);
                    let o = self.need(&o, kind::MAP | kind::OBJ, kind::MAP)?;
                    let ok = self.contains(&o, &i)?;
                    (self.index(&o, &i)?, ok)
                } else {
                    let (Some(t), Some(v)) = (tree.child(of, Role::Type), tree.child(of, Role::Value)) else { return Ok(()) };
                    let (t, v) = (self.type_value(fr.prog, tree.name(t))?, self.eval(fr, v)?);
                    let ok = self.instance(&v, &t)?;
                    (v, ok)
                };
                self.assign(fr, targets[0], v, declare)?;
                self.assign(fr, targets[1], V::Bool(ok), declare)
            }
            1 => {
                let v = self.eval(fr, values[0])?;
                let v = if tree.lang == Lang::Swift { self.swift_copy(tree, values[0], v)? } else { v };
                let v = match tree.child(n, Role::Type) {
                    Some(ty) if tree.lang == Lang::Rust => {
                        let k = self.progs[fr.prog as usize].ty(tree.name(ty)).hint.kinds;
                        self.gathered(v, k)?
                    }
                    Some(ty) => {
                        self.written_type(fr.prog, ty, &v)?;
                        v
                    }
                    _ => v,
                };
                // Named parameters and lists written `[]` in a typed place.
                self.bind(fr, &targets, v, declare)
            }
            _ => {
                let mut all = Vec::new();
                for v in &values {
                    all.push(self.eval(fr, *v)?);
                }
                if targets.len() == 1 {
                    let v = self.alloc(Obj::Tuple(all))?;
                    return self.assign(fr, targets[0], v, declare);
                }
                for (t, v) in targets.iter().zip(all) {
                    self.assign(fr, *t, v, declare)?;
                }
                Ok(())
            }
        }
    }

    /// `List<String> known = load();` says what `load` gives, in the languages
    /// where nearly every variable is written with its type.
    fn written_type(&mut self, prog: u8, ty: NodeId, v: &V) -> Res<()> {
        let prog = &self.progs[prog as usize];
        let V::Sym(id) = v else { return Ok(()) };
        if !crate::jvm::is(prog.tree.lang) || self.world.hint(*id).kinds != 0 {
            return Ok(());
        }
        let mut ty = prog.ty(prog.tree.name(ty));
        if ty.hint.kinds == 0 {
            return Ok(());
        }
        ty.hint.null |= self.world.hint(*id).null;
        crate::types::apply(&mut self.world, &self.names, *id, &ty, 0);
        Err(Stop::Restart)
    }

    pub(super) fn exec_loop(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        let label = self.run.label.take();
        let mine = if node.sym == NONE { label.unwrap_or(NONE) } else { self.sym(fr.prog, n) };
        let outer = fr.scope.clone();
        if self.r.block_scope {
            fr.scope = Scope::new(Some(outer.clone()), false);
        }
        let out = self.loop_in(fr, n, mine);
        fr.scope = outer;
        out
    }

    pub(super) fn loop_in(&mut self, fr: &mut Frame, n: NodeId, mine: Name) -> Res<Flow> {
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        let Some(body) = tree.child(n, Role::Body) else { return Ok(Flow::Next(V::Null)) };
        for init in tree.with_role(n, Role::Init) {
            self.exec(fr, init)?;
        }
        let targets: Vec<NodeId> = tree.with_role(n, Role::Target).collect();
        let mut lent = None;
        let it = match tree.child(n, Role::Iter) {
            Some(iter) if node.op == Op::ForEach => {
                let v = self.eval(fr, iter)?;
                let it = self.each(&v, targets.len())?;
                lent = lends(tree, n).filter(|_| self.kind_at(&v).is_ok_and(|k| k == kind::LIST)).map(|name| (name, v));
                Some(it)
            }
            _ => None,
        };
        let mut turn = 0;
        let mut first = true;
        loop {
            self.tick(1)?;
            let go = match &it {
                Some(it) => match self.step(it)? {
                    Some(v) => {
                        // A new variable per turn, for the closures that keep it.
                        let declare = self.r.block_scope;
                        if let Some(ty) = tree.child(n, Role::Type) {
                            self.written_type(fr.prog, ty, &v)?;
                        }
                        self.bind(fr, &targets, v, declare)?;
                        true
                    }
                    None => false,
                },
                None if first && node.op == Op::DoWhile => true,
                None => match tree.child(n, Role::Cond) {
                    Some(cond) => {
                        let v = self.eval(fr, cond)?;
                        self.truthy(&v)?
                    }
                    None => true,
                },
            };
            first = false;
            self.sides.insert((fr.prog, n, go));
            if !go {
                break;
            }
            self.real(fr, n);
            let flow = self.exec(fr, body)?;
            if let Some((name, items)) = &lent {
                let v = self.eval(fr, *name)?;
                self.set_index(items, &V::Int(turn), v)?;
                turn += 1;
            }
            match flow {
                Flow::Next(_) => {}
                Flow::Continue(l) if l == NONE || l == mine => {}
                Flow::Break(l) if l == NONE || l == mine => return Ok(Flow::Next(V::Null)),
                flow => return Ok(flow),
            }
            for step in tree.with_role(n, Role::Step) {
                self.exec(fr, step)?;
            }
        }
        match tree.child(n, Role::Else) {
            Some(other) => self.exec(fr, other),
            None => Ok(Flow::Next(V::Null)),
        }
    }

    /// Iterator of a `for`: Go and PHP give the key too when it is asked for.
    pub(super) fn each(&mut self, v: &V, targets: usize) -> Res<V> {
        let pairs = match self.r.lang {
            Lang::Go => true,
            Lang::Php => targets == 2,
            _ => false,
        };
        if !pairs {
            if self.r.lang == Lang::Php && self.kind_at(v)? == kind::MAP {
                return self.lib(F::Values, Args::of(vec![v.clone()]), 0).and_then(|v| self.iter(&v));
            }
            return self.iter(v);
        }
        let c = self.need(v, kind::STR | kind::SEQ | kind::INT | kind::OBJ, kind::LIST)?;
        if let V::Int(n) = c {
            let r = self.alloc(Obj::Range(0, n, 1))?;
            return self.iter(&r);
        }
        if self.kind(&c) == kind::MAP {
            let map = self.lib(if targets == 1 { F::Keys } else { F::Items }, Args::of(vec![c]), 0)?;
            return self.iter(&map);
        }
        let it = self.iter(v)?;
        if targets == 1 {
            // `for i := range xs`: the index alone.
            let n = self.drain(&it)?.len() as i128;
            let r = self.alloc(Obj::Range(0, n, 1))?;
            return self.iter(&r);
        }
        self.alloc(Obj::Iter(Iter::Enumerate(0, it)))
    }

    pub(super) fn exec_switch(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        let tree = self.progs[fr.prog as usize].tree;
        let subject = match tree.child(n, Role::Subject) {
            Some(s) => Some(self.eval(fr, s)?),
            None => None,
        };
        let cases: Vec<NodeId> = tree.with_role(n, Role::Case).collect();
        let mut chosen = None;
        for (i, case) in cases.iter().enumerate() {
            let patterns: Vec<NodeId> = tree.with_role(*case, Role::Pattern).collect();
            let mut hit = false;
            if let (Op::Receive, Some(ready)) = (tree.node(n).op, patterns.first()) {
                // `select`: the world says which channel is ready.
                let id = self.global("select");
                hit = self.oracle(id, i as u64, 50);
                self.sides.insert((fr.prog, *case, hit));
                if hit {
                    self.exec(fr, *ready)?;
                    chosen = Some(i);
                    break;
                }
                continue;
            }
            for pattern in &patterns {
                hit = match &subject {
                    Some(v) => self.matches(fr, *pattern, v)?,
                    None => {
                        let v = self.eval(fr, *pattern)?;
                        self.truthy(&v)?
                    }
                };
                if hit {
                    break;
                }
            }
            if patterns.is_empty() && tree.node(*case).is(flag::DEFAULT) {
                continue;
            }
            if hit {
                if let Some(guard) = tree.child(*case, Role::Guard) {
                    let v = self.eval(fr, guard)?;
                    hit = self.truthy(&v)?;
                }
            }
            self.sides.insert((fr.prog, *case, hit));
            if hit {
                chosen = Some(i);
                break;
            }
        }
        let default = || cases.iter().position(|c| tree.node(*c).is(flag::DEFAULT));
        let Some(mut at) = chosen.or_else(default) else { return Ok(Flow::Next(V::Null)) };
        loop {
            let Some(body) = tree.child(cases[at], Role::Body) else { return Ok(Flow::Next(V::Null)) };
            match self.exec(fr, body)? {
                Flow::Break(NONE) if self.r.lang != Lang::Kotlin => return Ok(Flow::Next(V::Null)),
                Flow::Break(l) if &*self.names.text(l) == "<yield>" => return Ok(Flow::Next(self.yielded.take().unwrap_or(V::Null))),
                Flow::Break(l) if &*self.names.text(l) == "fallthrough" && at + 1 < cases.len() => at += 1,
                Flow::Next(v) => {
                    // Nor does an arm written `case x -> …`, in Java.
                    let statement = !tree.node(n).is(flag::VALUED) && !tree.node(cases[at]).is(flag::VALUED);
                    at += 1;
                    if !(self.r.fall_through && statement) || at >= cases.len() {
                        return Ok(Flow::Next(v));
                    }
                }
                flow => return Ok(flow),
            }
        }
    }

    /// `return` in a block of Kotlin leaves the function around, `return@map` the block.
    fn leaves(&self, tree: &Tree, func: NodeId, n: NodeId) -> Res<bool> {
        let label = tree.name(n);
        if matches!(label, "" | "^") {
            return Ok(label == "^");
        }
        let given = |call: NodeId| tree.node(call).kind == Kind::Call && tree.with_role(call, Role::Arg).any(|a| a == func);
        let own = tree.name(func) == label
            || (0..func).rev().find(|c| given(*c)).and_then(|c| tree.child(c, Role::Callee)).is_some_and(|c| tree.name(c) == label);
        if own { Ok(false) } else { Err(Stop::Unsupported("return from a function around".into())) }
    }

    /// Does `v` match, binding the names of the pattern?
    pub(super) fn matches(&mut self, fr: &mut Frame, pattern: NodeId, v: &V) -> Res<bool> {
        self.tick(1)?;
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(pattern);
        let binds = matches!(self.r.lang, Lang::Python | Lang::Rust);
        match node.kind {
            Kind::Name if matches!(self.r.lang, Lang::CSharp | Lang::Swift) && tree.name(pattern) == "_" => Ok(true),
            Kind::Type => {
                let ty = self.type_value(fr.prog, tree.name(pattern))?;
                self.instance(v, &ty)
            }
            Kind::Unary if matches!(node.op, Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Ne) => {
                let Some(other) = tree.child(pattern, Role::Value) else { return Ok(false) };
                let other = self.eval(fr, other)?;
                let v = self.binary(node.op, v, &other)?;
                self.truthy(&v)
            }
            // `x?`, which is `.some(x)`
            Kind::Composite if tree.lang == Lang::Swift && tree.child(pattern, Role::Type).is_some_and(|t| tree.name(t) == ".some") => {
                if self.null_test(v)? {
                    return Ok(false);
                }
                match tree.children(pattern).nth(1) {
                    Some(inner) => self.matches(fr, inner, v),
                    None => Ok(true),
                }
            }
            Kind::Member if tree.lang == Lang::Swift && tree.child(pattern, Role::Object).is_none() && self.swift_case(v).is_some() => {
                Ok(self.swift_case(v).is_some_and(|case| case == tree.name(pattern)))
            }
            // `in 1..10`, `!is Text`
            Kind::Unary if self.r.lang == Lang::Kotlin && matches!(node.op, Op::In | Op::NotIn | Op::Not) => {
                let Some(inner) = tree.child(pattern, Role::Value) else { return Ok(false) };
                if node.op == Op::Not && tree.node(inner).kind == Kind::Type {
                    return self.matches(fr, inner, v).map(|yes| !yes);
                }
                let c = self.eval(fr, inner)?;
                if node.op == Op::Not {
                    let other = V::Bool(!self.truthy(&c)?);
                    return self.eq(v, &other);
                }
                self.contains(&c, v).map(|has| has == (node.op == Op::In))
            }
            Kind::Composite => self.matches_object(fr, pattern, v),
            Kind::Map if binds => {
                for entry in tree.children(pattern) {
                    let (Some(key), Some(value)) = (tree.child(entry, Role::Key), tree.child(entry, Role::Value)) else { continue };
                    let key = self.eval(fr, key)?;
                    let c = self.need(v, kind::MAP | kind::OBJ, kind::MAP)?;
                    if self.kind(&c) & (kind::MAP | kind::OBJ) == 0 || !self.contains(&c, &key)? {
                        return Ok(false);
                    }
                    let part = self.index(&c, &key)?;
                    if !self.matches(fr, value, &part)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Kind::Name if binds => {
                let text = tree.name(pattern);
                if text == "_" {
                    return Ok(true);
                }
                if self.r.lang == Lang::Rust && text == "None" {
                    return self.null_test(v);
                }
                if text.starts_with(|c: char| c.is_uppercase()) && self.r.lang == Lang::Rust {
                    let p = self.eval(fr, pattern)?;
                    return self.eq(v, &p);
                }
                let name = self.sym(fr.prog, pattern);
                self.store(fr, name, v.clone(), true)?;
                Ok(true)
            }
            Kind::Set => {
                for option in tree.children(pattern) {
                    if self.matches(fr, option, v)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Kind::Binary if node.op == Op::BitOr && binds => {
                for option in tree.children(pattern) {
                    if self.matches(fr, option, v)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Kind::Tuple | Kind::List if binds || self.r.lang == Lang::Swift => {
                let parts: Vec<NodeId> = tree.children(pattern).collect();
                let c = self.need(v, kind::LIST | kind::TUPLE, kind::LIST)?;
                if self.kind(&c) & (kind::LIST | kind::TUPLE) == 0 {
                    return Ok(false);
                }
                let items = self.drain(&c)?;
                let star = parts.iter().position(|p| tree.node(*p).kind == Kind::Spread);
                let fits = match star {
                    Some(_) => items.len() + 1 >= parts.len(),
                    None => items.len() == parts.len(),
                };
                if !fits {
                    return Ok(false);
                }
                let shift = items.len() as i64 - parts.len() as i64;
                for (i, part) in parts.iter().enumerate() {
                    if Some(i) == star {
                        let end = (i as i64 + shift + 1) as usize;
                        let rest = self.list(items[i..end].to_vec())?;
                        if let Some(name) = tree.child(*part, Role::Value) {
                            self.assign(fr, name, rest, true)?;
                        }
                        continue;
                    }
                    let at = if star.is_some_and(|s| i > s) { (i as i64 + shift) as usize } else { i };
                    if !self.matches(fr, *part, &items[at])? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Kind::Item => {
                if let Some(inner) = tree.child(pattern, Role::Value) {
                    if !self.matches(fr, inner, v)? {
                        return Ok(false);
                    }
                }
                if let Some(target) = tree.child(pattern, Role::Target) {
                    self.assign(fr, target, v.clone(), true)?;
                }
                Ok(true)
            }
            Kind::Range => {
                let mut ok = true;
                if let Some(lo) = tree.child(pattern, Role::Lo) {
                    let lo = self.eval(fr, lo)?;
                    ok &= self.binary(Op::Ge, v, &lo).map(|v| matches!(v, V::Bool(true)))?;
                }
                if let Some(hi) = tree.child(pattern, Role::Hi) {
                    let hi = self.eval(fr, hi)?;
                    let op = if node.is(flag::INCLUSIVE) { Op::Le } else { Op::Lt };
                    ok &= self.binary(op, v, &hi).map(|v| matches!(v, V::Bool(true)))?;
                }
                Ok(ok)
            }
            Kind::Call if binds => {
                Err(Stop::Unsupported(format!("pattern {}", node.kind.word())))
            }
            _ => {
                let p = self.eval(fr, pattern)?;
                self.real(fr, pattern);
                self.eq(v, &p)
            }
        }
    }

    /// `Some(x)`, `Point(x=0)`, `Circle { r, .. }`.
    pub(super) fn matches_object(&mut self, fr: &mut Frame, pattern: NodeId, v: &V) -> Res<bool> {
        let tree = self.progs[fr.prog as usize].tree;
        let ty = tree.child(pattern, Role::Type);
        let parts: Vec<NodeId> = tree.children(pattern).filter(|c| Some(*c) != ty).collect();
        let name = ty.map_or("", |t| tree.name(t));
        if self.r.lang == Lang::Rust {
            let inner = match name.rsplit(':').next() {
                Some("Some") => (!self.null_test(v)?).then(|| v.clone()),
                Some("Ok") => if self.failure(v)?.is_none() { Some(v.clone()) } else { None },
                Some("Err") => self.failure(v)?,
                _ => Some(V::Undef),
            };
            match (inner, parts.first()) {
                (None, _) => return Ok(false),
                (Some(V::Undef), _) => {}
                (Some(_), None) => return Ok(true),
                (Some(inner), Some(part)) => return self.matches(fr, *part, &inner),
            }
        }
        if let Some(case) = self.swift_case(v).filter(|_| name.starts_with('.')) {
            if case != name[1..] {
                return Ok(false);
            }
        } else if ty.is_some() {
            let class = if tree.lang == Lang::Swift { V::Sym(self.global(name)) } else { self.type_value(fr.prog, name)? };
            if !self.instance(v, &class)? {
                return Ok(false);
            }
        }
        for (i, part) in parts.iter().enumerate() {
            let node = *tree.node(*part);
            let (value, inner) = match node.kind {
                Kind::Spread => continue,
                Kind::Entry | Kind::NamedArg => {
                    let name = self.sym(fr.prog, *part);
                    let Some(inner) = tree.child(*part, Role::Value) else { continue };
                    (self.attr(v, name)?, inner)
                }
                _ => (match self.look(v)? {
                    V::Sym(id) => V::Sym(self.path(P::Field(id, i as u32))),
                    V::Ref(id) => match self.obj(id) {
                        Obj::Object(_, fields) if i < fields.len() => fields[i].1.clone(),
                        _ => return Ok(false),
                    },
                    // `str(s)` binds the value itself.
                    other => other,
                }, *part),
            };
            if !self.matches(fr, inner, &value)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn exec_try(&mut self, fr: &mut Frame, n: NodeId) -> Res<Flow> {
        let tree = self.progs[fr.prog as usize].tree;
        let Some(body) = tree.child(n, Role::Body) else { return Ok(Flow::Next(V::Null)) };
        let mut out = self.exec(fr, body);
        let handled = |out: &Res<Flow>| matches!(out, Err(Stop::Raise(_)));
        self.sides.insert((fr.prog, n, handled(&out)));
        if let Err(Stop::Raise(r)) = &out {
            let r = r.clone();
            for clause in tree.with_role(n, Role::Catch) {
                let types: Vec<&str> = tree.with_role(clause, Role::Type).map(|t| tree.name(t)).collect();
                let catches = |t: &str| if tree.lang == Lang::Swift { Self::swift_catches(t, &r.ty) } else { rules::catches(t, &r.ty) };
                if !types.is_empty() && !types.iter().any(|t| catches(t)) {
                    continue;
                }
                if let Some(target) = tree.child(clause, Role::Target) {
                    let v = if r.value.is_null() { self.alloc(Obj::Exc(r.ty.clone(), vec![]))? } else { r.value.clone() };
                    self.assign(fr, target, v, true)?;
                }
                let before = fr.raised.replace(r);
                out = match tree.child(clause, Role::Body) {
                    Some(body) => self.exec(fr, body),
                    None => Ok(Flow::Next(V::Null)),
                };
                fr.raised = before;
                break;
            }
        } else if let (Ok(Flow::Next(_)), Some(other)) = (&out, tree.child(n, Role::Else)) {
            out = self.exec(fr, other);
        }
        if matches!(out, Err(Stop::Restart | Stop::Limit(_) | Stop::Unsupported(_))) {
            return out;
        }
        if let Some(last) = tree.child(n, Role::Finally) {
            match self.exec(fr, last)? {
                Flow::Next(_) => {}
                // `return` in `finally` wins.
                flow => return Ok(flow),
            }
        }
        out
    }
}

/// The variable of a loop that is the item itself, when the loop writes to it:
/// `for (auto& x : xs) x *= 2` in C++, `foreach ($xs as &$x)` in PHP.
fn lends(tree: &Tree, n: NodeId) -> Option<NodeId> {
    let targets: Vec<NodeId> = tree.with_role(n, Role::Target).collect();
    let [target] = targets[..] else { return None };
    let name = match tree.lang {
        Lang::Cpp => tree.child(n, Role::Type).filter(|t| tree.name(*t).ends_with('&') && !tree.name(*t).starts_with("const")).map(|_| target),
        Lang::Php if tree.node(target).op == Op::Ref => tree.child(target, Role::Value),
        _ => None,
    }?;
    let writes = |id: NodeId| tree.node(id).kind == Kind::Assign && tree.with_role(id, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == tree.name(name));
    let body = tree.child(n, Role::Body)?;
    tree.subtree(body).any(writes).then_some(name)
}
