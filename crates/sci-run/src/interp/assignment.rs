//! Assignment targets.
use super::*;

impl<'t> M<'t> {
    pub(super) fn bind(&mut self, fr: &mut Frame, targets: &[NodeId], v: V, declare: bool) -> Res<()> {
        match targets {
            [] => Ok(()),
            [one] => self.assign(fr, *one, v, declare),
            many => self.unpack(fr, many, &v, declare),
        }
    }

    pub(super) fn unpack(&mut self, fr: &mut Frame, targets: &[NodeId], v: &V, declare: bool) -> Res<()> {
        let tree = self.progs[fr.prog as usize].tree;
        let star = targets.iter().position(|t| tree.node(*t).kind == Kind::Spread);
        if let V::Sym(id) = v {
            let hint = self.world.hint(*id);
            if star.is_none() && hint.kinds & (kind::TUPLE | kind::LIST | kind::OBJ) == 0 && !hint.declared {
                self.learn(*id, |h| {
                    h.kinds |= kind::TUPLE;
                    h.arity = targets.len() as u8;
                })?;
            }
        }
        let items = match (self.look(v)?, v) {
            // An object with fields that can also be taken apart: a named tuple.
            (V::Sym(id), V::Sym(_)) if star.is_none() => {
                (0..targets.len() as u32).map(|i| V::Sym(self.path(P::Field(id, i)))).collect()
            }
            _ => self.drain(v)?,
        };
        let strict = matches!(self.r.lang, Lang::Python | Lang::Rust | Lang::Go | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift);
        let get = |i: usize| items.get(i).cloned().unwrap_or(V::Undef);
        match star {
            None => {
                // `val (first, second) = names` leaves the rest.
                let more = self.r.lang == Lang::Kotlin && items.len() > targets.len();
                if strict && !more && items.len() != targets.len() {
                    // A key was guessed to be text; it is taken apart here.
                    if let V::Str(s) = v {
                        let keys = self.run.made.iter().filter(|(_, m)| matches!(m, V::Str(t) if t == s)).map(|(id, _)| *id);
                        if let Some(key) = keys.filter(|k| matches!(self.world.node(*k), P::Key(..))).min() {
                            self.learn(key, |h| {
                                h.kinds = kind::TUPLE;
                                h.arity = targets.len() as u8;
                            })?;
                        }
                    }
                    return self.fail(Fail::Value);
                }
                for (i, t) in targets.iter().enumerate() {
                    self.assign(fr, *t, get(i), declare)?;
                }
            }
            Some(at) => {
                let after = targets.len() - at - 1;
                if strict && items.len() < at + after {
                    return self.fail(Fail::Value);
                }
                for (i, t) in targets[..at].iter().enumerate() {
                    self.assign(fr, *t, get(i), declare)?;
                }
                let end = items.len().saturating_sub(after).max(at.min(items.len()));
                let middle = self.list(items[at.min(items.len())..end].to_vec())?;
                if let Some(name) = tree.child(targets[at], Role::Value) {
                    self.assign(fr, name, middle, declare)?;
                }
                for (i, t) in targets[at + 1..].iter().enumerate() {
                    self.assign(fr, *t, get(end + i), declare)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn assign(&mut self, fr: &mut Frame, target: NodeId, v: V, declare: bool) -> Res<()> {
        self.tick(1)?;
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(target);
        match node.kind {
            Kind::Name => {
                let name = self.sym(fr.prog, target);
                self.run.blank.remove(&name);
                self.store(fr, name, v, declare)
            }
            Kind::Member => {
                let name = match self.holes.get(&target).copied() {
                    Some(Hole::Attribute(other)) if fr.prog == 0 => self.sym(1, other),
                    _ => self.sym(fr.prog, target),
                };
                match tree.child(target, Role::Object) {
                    Some(object) if self.swift_own(fr, object) => {
                        self.run.globals.insert(name, v.clone());
                        let path = self.path(P::Global(name));
                        self.wrote(path, &v)
                    }
                    Some(object) => {
                        let object = self.eval(fr, object)?;
                        self.set_attr(&object, name, v)
                    }
                    None => self.store(fr, name, v, declare),
                }
            }
            Kind::Index => {
                let object = match tree.child(target, Role::Object) {
                    Some(o) => self.eval(fr, o)?,
                    None => return self.fail(Fail::Type),
                };
                match tree.child(target, Role::Index) {
                    Some(index) => {
                        let key = self.eval(fr, index)?;
                        self.set_index(&object, &key, v)
                    }
                    // `$xs[] = v`
                    None => self.lib(F::Push, Args::of(vec![object, v]), 0).map(|_| ()),
                }
            }
            Kind::Tuple | Kind::List => {
                let targets: Vec<NodeId> = tree.children(target).collect();
                self.unpack(fr, &targets, &v, declare)
            }
            Kind::Let | Kind::Assign => {
                // A pattern with a default value.
                let targets: Vec<NodeId> = tree.with_role(target, Role::Target).collect();
                let v = match (matches!(v, V::Undef), tree.child(target, Role::Value)) {
                    (true, Some(default)) => self.eval(fr, default)?,
                    _ => v,
                };
                self.bind(fr, &targets, v, declare)
            }
            Kind::Map | Kind::Composite => {
                for entry in tree.children(target) {
                    if tree.node(entry).kind != Kind::Entry {
                        if tree.node(entry).kind == Kind::Name {
                            let name = self.sym(fr.prog, entry);
                            let part = self.attr(&v, name)?;
                            self.store(fr, name, part, declare)?;
                            continue;
                        }
                        if tree.node(entry).kind == Kind::Type {
                            continue;
                        }
                        if let (Kind::Spread, Some(to)) = (tree.node(entry).kind, tree.child(entry, Role::Value)) {
                            // `...rest`: all but the names before it.
                            let taken: Vec<&str> = tree.children(target).map(|e| tree.name(e)).collect();
                            let callee = self.global("...");
                            let rest = self.ask(callee, Args::of(vec![v.clone(), V::str(&taken.join(","))]), false, entry)?;
                            self.assign(fr, to, rest, declare)?;
                            continue;
                        }
                        return Err(Stop::Unsupported("pattern".into()));
                    }
                    let part = match tree.child(entry, Role::Key) {
                        Some(key) if tree.node(entry).sym == NONE => {
                            let key = self.eval(fr, key)?;
                            self.index(&v, &key)?
                        }
                        _ => {
                            let name = self.sym(fr.prog, entry);
                            self.attr(&v, name)?
                        }
                    };
                    if let Some(to) = tree.child(entry, Role::Value) {
                        self.assign(fr, to, part, declare)?;
                    }
                }
                Ok(())
            }
            Kind::Unary if matches!(node.op, Op::Deref | Op::Ref | Op::RefMut) => {
                let Some(inner) = tree.child(target, Role::Value) else { return Ok(()) };
                if node.op != Op::Deref {
                    return self.assign(fr, inner, v, declare);
                }
                if let Some((map, key)) = self.entry(fr, inner, true)? {
                    return self.set_index(&map, &key, v);
                }
                if tree.lang == Lang::Rust && tree.node(inner).kind == Kind::Name {
                    return self.assign(fr, inner, v, false);
                }
                match self.eval(fr, inner)? {
                    V::Sym(id) => self.set_index(&V::Sym(id), &V::Int(0), v),
                    _ => Err(Stop::Unsupported("write through a pointer".into())),
                }
            }
            // `m(row, column) = v` in C++.
            Kind::Call if tree.lang == Lang::Cpp => {
                let place = self.eval(fr, target)?;
                if matches!(place, V::Ref(_)) {
                    return Err(Stop::Unsupported("write to an answer".into()));
                }
                let callee = self.global("=");
                self.ask(callee, Args::of(vec![place, v]), true, target).map(|_| ())
            }
            Kind::Opaque if tree.name(target).contains("wildcard") => Ok(()),
            // `[, x]`
            Kind::Literal if node.op == Op::Undefined => Ok(()),
            k => Err(Stop::Unsupported(format!("assignment to {}", k.word()))),
        }
    }

    pub(super) fn store(&mut self, fr: &mut Frame, name: Name, v: V, declare: bool) -> Res<()> {
        if &*self.names.text(name) == "_" {
            return Ok(());
        }
        if declare {
            fr.scope.declare(name, v);
            return Ok(());
        }
        // The function that owns the name, past `global` and `nonlocal`.
        let mut scope = Some(fr.scope.clone());
        let mut local = None;
        while let Some(s) = scope {
            let outer = s.outer.borrow().iter().find(|(n, _)| *n == name).copied();
            if let Some((_, global)) = outer {
                if global {
                    local = None;
                    break;
                }
                if let Some(parent) = &s.parent {
                    if parent.set(name, &v) {
                        return Ok(());
                    }
                }
                break;
            }
            if s.vars.borrow().iter().any(|(n, _)| *n == name) {
                s.declare(name, v);
                return Ok(());
            }
            if s.function && self.r.assign_local {
                // Ruby blocks and comprehensions write to the enclosing method.
                let lambda = self.r.lang == Lang::Ruby;
                if !lambda || !s.parent.as_ref().is_some_and(|p| p.get(name).is_some()) {
                    local = Some(s.clone());
                    break;
                }
            }
            scope = s.parent.clone();
        }
        if let Some(s) = local {
            s.declare(name, v);
            return Ok(());
        }
        self.run.globals.insert(name, v.clone());
        let path = self.path(P::Global(name));
        self.wrote(path, &v)
    }
}
