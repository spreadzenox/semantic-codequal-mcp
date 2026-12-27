//! Values of the invented world: read once, then remembered.
use super::*;

impl<'t> M<'t> {
    pub fn learn(&mut self, id: PathId, change: impl FnOnce(&mut crate::world::Hint)) -> Res<()> {
        if self.world.learn(id, change) {
            return Err(Stop::Restart);
        }
        Ok(())
    }

    /// `id` is used as one of `accept`; if nothing says it can be, it may be `default`.
    pub(super) fn typed(&mut self, id: PathId, accept: u16, default: u16) -> Res<()> {
        let hint = self.world.hint(id);
        if hint.kinds & accept != 0 || hint.declared && hint.kinds != 0 {
            return Ok(());
        }
        self.learn(id, |h| {
            // An object can also be iterated, indexed and measured.
            if default == kind::OBJ && !h.declared {
                h.kinds &= !kind::SEQ;
            }
            if h.kinds & kind::OBJ == 0 || default & kind::SEQ == 0 {
                h.kinds |= default;
            }
        })
    }

    /// What the world holds at `id`: a value, or the symbol itself for objects.
    pub fn conc(&mut self, id: PathId) -> Res<V> {
        if let Some(v) = self.run.made.get(&id) {
            return Ok(v.clone());
        }
        let hint = self.world.hint(id);
        let nullable = (hint.null
            || hint.truth && !hint.declared && hint.kinds & !kind::OBJ == 0)
            && !(self.world.is_large(id) && hint.kinds & kind::SEQ != 0);
        let v = if nullable && self.world.roll(id, 1) % 100 < self.share(0x11, 25) {
            V::Null
        } else {
            let options: Vec<u16> =
                (0..10).map(|b| 1 << b).filter(|k| hint.kinds & k != 0).collect();
            let pick = match options.len() {
                0 => kind::OBJ,
                n => options[self.world.roll(id, 2) as usize % n],
            };
            match self.mistyped(id, pick, hint) {
                Some(v) => v,
                None => self.invent(id, pick, hint)?,
            }
        };
        self.run.made.insert(id, v.clone());
        Ok(v)
    }

    /// Where no type is written, a number may come as text and a text as a
    /// number: `"3"` for `3`.
    fn mistyped(&self, id: PathId, pick: u16, hint: crate::world::Hint) -> Option<V> {
        let free = matches!(self.r.lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Ruby | Lang::Php);
        if !free || self.cross || hint.declared || self.meter.is_some() || !self.world.roll(id, 4).is_multiple_of(32) {
            return None;
        }
        let n = self.world.int(id, false);
        match pick {
            kind::INT | kind::FLOAT if hint.kinds & !kind::NUM == 0 => Some(V::Str(n.to_string().into())),
            kind::STR if hint.kinds == kind::STR => Some(V::Int(n)),
            _ => None,
        }
    }

    pub(super) fn invent(&mut self, id: PathId, pick: u16, hint: crate::world::Hint) -> Res<V> {
        let made = match pick {
            kind::BOOL => {
                let r = self.world.roll(id, 3);
                return Ok(V::Bool(if self.meter.is_some() { r % 100 < self.share(0x12, 50) } else { r.is_multiple_of(2) }));
            }
            kind::INT => return Ok(V::Int(self.world.int(id, hint.unsigned))),
            kind::FLOAT => return Ok(V::Float(self.world.int(id, false) as f64 / 2.0)),
            kind::STR => return Ok(V::Str(self.world.string(id))),
            kind::BYTES => return Ok(V::Bytes(self.world.string(id).as_bytes().into())),
            kind::LIST => {
                let n = self.world.length(id) as u32;
                let items = (0..n).map(|i| V::Sym(self.path(P::Elem(id, i)))).collect();
                if hint.variadic { Obj::Tuple(items) } else { Obj::List(items) }
            }
            kind::TUPLE => {
                let n = if hint.arity == 0 { 2 } else { hint.arity as u32 };
                Obj::Tuple((0..n).map(|i| V::Sym(self.path(P::Field(id, i)))).collect())
            }
            kind::SET => {
                let mut items: Vec<V> = Vec::new();
                for i in 0..self.world.length(id) as u32 {
                    let item = V::Sym(self.path(P::Elem(id, i)));
                    if !self.has(&items, &item)? {
                        items.push(item);
                    }
                }
                Obj::Set(items)
            }
            kind::MAP => {
                let mut keys: Vec<V> = Vec::new();
                for i in 0..self.world.length(id) as u32 {
                    let key = self.path(P::Key(id, i));
                    self.typed(key, u16::MAX, kind::STR)?;
                    let key = self.conc(key)?;
                    if !self.has(&keys, &key)? {
                        keys.push(key);
                    }
                }
                let items = keys.into_iter().enumerate();
                Obj::Map(items.map(|(i, k)| (k, V::Sym(self.path(P::Elem(id, i as u32))))).collect(), None)
            }
            _ => return Ok(V::Sym(id)),
        };
        let v = self.alloc(made)?;
        if let V::Ref(r) = v {
            self.run.heap[r as usize].origin = Some(id);
        }
        Ok(v)
    }

    pub(crate) fn has(&mut self, items: &[V], v: &V) -> Res<bool> {
        for item in items {
            if self.eq(item, v)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The value behind `v`, without asking anything of it.
    pub fn look(&mut self, v: &V) -> Res<V> {
        match v {
            V::Sym(id) => {
                let v = self.conc(*id)?;
                if !matches!(v, V::Sym(_)) && self.run.looked.last() != Some(id) {
                    if self.run.looked.len() >= 6 {
                        self.run.looked.remove(0);
                    }
                    self.run.looked.push(*id);
                }
                Ok(v)
            }
            v => Ok(v.clone()),
        }
    }

    /// The value behind `v`, used as one of `accept`.
    pub fn need(&mut self, v: &V, accept: u16, default: u16) -> Res<V> {
        if let V::Sym(id) = v {
            self.typed(*id, accept, default)?;
        }
        self.look(v)
    }

    /// `T x;` where nobody knows `T`: some value, another for each variable.
    pub(super) fn unvalued(&mut self, ty: &str) -> V {
        self.run.built += 1;
        let callee = self.global(ty);
        V::Sym(self.path(P::Call(callee, self.run.built, 0)))
    }

    /// `T x; fill(x);`: a variable given to a function nobody knows before it
    /// has a value is an answer of that function.
    pub(super) fn filled(&mut self, fr: &mut Frame, call: NodeId, answer: PathId) -> Res<()> {
        let tree = self.progs[fr.prog as usize].tree;
        for (i, arg) in tree.with_role(call, Role::Arg).enumerate() {
            let arg = match tree.node(arg) {
                n if n.kind == Kind::Unary && n.op == Op::Ref => tree.child(arg, Role::Value).unwrap_or(arg),
                _ => arg,
            };
            if tree.node(arg).kind != Kind::Name || fr.prog == 0 && self.holes.contains_key(&arg) {
                continue;
            }
            let name = self.sym(fr.prog, arg);
            let Some(ty) = self.run.blank.remove(&name) else { continue };
            let untouched = match self.eval(fr, arg)? {
                V::Ref(id) => match self.obj(id) {
                    Obj::List(items) | Obj::Set(items) => items.is_empty(),
                    Obj::Map(items, _) => items.is_empty(),
                    _ => false,
                },
                V::Sym(_) => false,
                _ => true,
            };
            if untouched {
                let out = self.names.id(&format!("<out {i}>"));
                let path = self.path(P::Attr(answer, out, 0));
                let ty = self.progs[fr.prog as usize].ty(&ty);
                types::apply(&mut self.world, &self.names, path, &ty, 0);
                self.assign(fr, arg, V::Sym(path), false)?;
            }
        }
        Ok(())
    }

    pub(super) fn unknown(&self, v: &V) -> Option<PathId> {
        match v {
            V::Sym(id) if self.world.hint(*id).kinds == 0 => Some(*id),
            _ => None,
        }
    }

    pub fn kind(&self, v: &V) -> u16 {
        match v {
            V::Undef | V::Null => 0,
            V::Bool(_) => kind::BOOL,
            V::Int(_) => kind::INT,
            V::Float(_) => kind::FLOAT,
            V::Str(_) => kind::STR,
            V::Bytes(_) => kind::BYTES,
            V::Sym(_) | V::Lib(_) => kind::OBJ,
            V::Ref(id) => match self.obj(*id) {
                Obj::List(_) => kind::LIST,
                Obj::Tuple(_) => kind::TUPLE,
                Obj::Set(_) => kind::SET,
                Obj::Map(..) => kind::MAP,
                Obj::Iter(_) | Obj::Range(..) => library::ITER,
                Obj::Match(..) => library::MATCH,
                Obj::Regex(_) => library::REGEX,
                Obj::Frac(..) => kind::FLOAT,
                _ => kind::OBJ,
            },
        }
    }

    pub fn kind_at(&mut self, v: &V) -> Res<u16> {
        let v = self.look(v)?;
        Ok(self.kind(&v))
    }

    pub(super) fn epoch(&self, id: PathId) -> u32 {
        self.run.epochs.get(&self.world.root(id)).copied().unwrap_or(0)
    }

    pub(super) fn effect(&mut self, id: PathId) {
        *self.run.epochs.entry(self.world.root(id)).or_default() += 1;
    }

    /// A yes or no the world decides about a pair of values.
    pub(super) fn oracle(&mut self, id: PathId, other: u64, percent: u64) -> bool {
        mix(self.world.roll(id, 21), other) % 100 < percent
    }
}
