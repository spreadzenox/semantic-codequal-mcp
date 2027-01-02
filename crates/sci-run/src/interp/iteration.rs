//! Iterators and unpacking.
use super::*;

impl<'t> M<'t> {
    /// Something `step` can advance.
    pub fn iter(&mut self, v: &V) -> Res<V> {
        let c = self.need(v, kind::STR | kind::BYTES | kind::SEQ | kind::OBJ, kind::LIST)?;
        if let (V::Ref(id), true) = (&c, self.sorts_keys()) {
            if let Obj::Set(v) = self.obj(*id).clone() {
                let v = self.sorted_pairs(v.into_iter().map(|v| (v, V::Null)).collect())?;
                return self.alloc(Obj::Iter(Iter::Buf(v.into_iter().map(|p| p.0).collect(), false)));
            }
        }
        if let (V::Str(s), Lang::CSharp | Lang::Java | Lang::Kotlin) = (&c, self.r.lang) {
            self.no_pair(s)?;
        }
        let items: VecDeque<V> = match &c {
            V::Str(s) if self.r.char_is_int => s.chars().map(|c| V::Int(c as i128)).collect(),
            V::Str(s) => s.chars().map(|c| V::Str(c.to_string().into())).collect(),
            V::Bytes(b) => b.iter().map(|c| V::Int(*c as i128)).collect(),
            V::Sym(id) => {
                let n = self.world.length(*id) as u32;
                (0..n).map(|i| V::Sym(self.path(P::Elem(*id, i)))).collect()
            }
            V::Ref(id) => match self.obj(*id) {
                Obj::Iter(_) => return Ok(c),
                Obj::List(v) | Obj::Tuple(v) => v.iter().cloned().collect(),
                Obj::Set(v) => {
                    if self.r.lang == Lang::Python {
                        self.run.unordered.set(true);
                    }
                    v.iter().cloned().collect()
                }
                Obj::Map(v, _) if self.r.lang == Lang::Python => v.iter().map(|(k, _)| k.clone()).collect(),
                Obj::Map(v, _) => {
                    let pairs: Vec<_> = v.clone();
                    let mut out = VecDeque::new();
                    for (k, v) in pairs {
                        out.push_back(self.alloc(Obj::Tuple(vec![k, v]))?);
                    }
                    out
                }
                Obj::Range(a, b, s) => {
                    let (a, b, s) = (*a, *b, *s);
                    let n = range_len(a, b, s);
                    if n > ITEMS {
                        let all = (0..ITEMS as i128).map(|i| V::Int(a + s * i)).collect();
                        return self.alloc(Obj::Iter(Iter::Buf(all, true)));
                    }
                    (0..n as i128).map(|i| V::Int(a + s * i)).collect()
                }
                Obj::Object(None, fields) => fields.iter().map(|(n, _)| V::Str(self.names.text(*n))).collect(),
                _ => return self.fail(Fail::Type),
            },
            _ => return self.fail(if c.is_null() { Fail::Null } else { Fail::Type }),
        };
        self.alloc(Obj::Iter(Iter::Buf(items, false)))
    }

    /// Next value of an iterator made by `iter`.
    pub fn step(&mut self, it: &V) -> Res<Option<V>> {
        self.nested(|m| m.step_in(it))
    }

    pub(super) fn step_in(&mut self, it: &V) -> Res<Option<V>> {
        self.tick(1)?;
        self.scanned(1);
        let V::Ref(id) = it else { return self.fail(Fail::Type) };
        let id = *id as usize;
        // Taken out while it runs, so that it can use the machine.
        let empty = Obj::Iter(Iter::Buf(VecDeque::new(), false));
        let mut obj = std::mem::replace(&mut self.run.heap[id].obj, empty);
        let out = match &mut obj {
            Obj::Iter(state) => self.advance(state),
            _ => self.fail(Fail::Type),
        };
        self.run.heap[id].obj = obj;
        out
    }

    pub(super) fn advance(&mut self, state: &mut Iter) -> Res<Option<V>> {
        Ok(match state {
            Iter::Buf(items, cut) => match items.pop_front() {
                None if *cut => return Err(Stop::Limit("length of a sequence")),
                v => v,
            },
            Iter::Count(at, by) => {
                let v = *at;
                *at = at.saturating_add(*by);
                Some(V::Int(v))
            }
            Iter::Repeat(v) => Some(v.clone()),
            Iter::Cycle(items, at) => {
                if items.is_empty() {
                    return Ok(None);
                }
                *at += 1;
                Some(items[(*at - 1) % items.len()].clone())
            }
            Iter::Map(f, inners) => {
                let mut args = Vec::new();
                for inner in inners.iter() {
                    match self.step(inner)? {
                        Some(v) => args.push(v),
                        None => return Ok(None),
                    }
                }
                Some(self.call(f, Args::of(args))?)
            }
            Iter::Filter(f, inner, keep) => loop {
                let Some(v) = self.step(inner)? else { return Ok(None) };
                let test = if f.is_null() { v.clone() } else { self.call(f, Args::of(vec![v.clone()]))? };
                if self.truthy(&test)? == *keep {
                    break Some(v);
                }
            },
            Iter::Enumerate(at, inner) => match self.step(inner)? {
                Some(v) => {
                    *at += 1;
                    let pair = if self.r.lang == Lang::Ruby { vec![v, V::Int(*at - 1)] } else { vec![V::Int(*at - 1), v] };
                    Some(self.alloc(Obj::Tuple(pair))?)
                }
                None => None,
            },
            Iter::Zip(inners) => {
                let mut row = Vec::new();
                for inner in inners.iter() {
                    match self.step(inner)? {
                        Some(v) => row.push(v),
                        None => return Ok(None),
                    }
                }
                if row.is_empty() { None } else { Some(self.alloc(Obj::Tuple(row))?) }
            }
            Iter::Chain(inners) => loop {
                let Some(first) = inners.front().cloned() else { return Ok(None) };
                let it = self.iter(&first)?;
                inners[0] = it.clone();
                if let Some(v) = self.step(&it)? {
                    break Some(v);
                }
                inners.pop_front();
            },
            Iter::TakeWhile(f, inner, open) => {
                if !*open {
                    return Ok(None);
                }
                let Some(v) = self.step(inner)? else { return Ok(None) };
                let test = self.call(f, Args::of(vec![v.clone()]))?;
                *open = self.truthy(&test)?;
                open.then_some(v)
            }
            Iter::DropWhile(f, inner, dropping) => loop {
                let Some(v) = self.step(inner)? else { return Ok(None) };
                if *dropping {
                    let test = self.call(f, Args::of(vec![v.clone()]))?;
                    if self.truthy(&test)? {
                        continue;
                    }
                    *dropping = false;
                }
                break Some(v);
            },
            Iter::Take(left, inner) => {
                if *left == 0 {
                    return Ok(None);
                }
                *left -= 1;
                self.step(inner)?
            }
            Iter::Comp(c) => self.comp_next(c)?,
        })
    }

    pub fn drain(&mut self, v: &V) -> Res<Vec<V>> {
        if let V::Ref(id) = v {
            let sorts = self.sorts_keys();
            if let Obj::List(v) | Obj::Tuple(v) | Obj::Set(v) = self.obj(*id) {
                if !(sorts && matches!(self.obj(*id), Obj::Set(_))) {
                    if matches!(self.obj(*id), Obj::Set(_)) && self.r.lang == Lang::Python {
                        self.run.unordered.set(true);
                    }
                    let v = v.clone();
                    self.tick(v.len() as u64 / 4)?;
                    self.scanned(v.len());
                    return Ok(v);
                }
            }
        }
        let it = self.iter(v)?;
        let mut out = Vec::new();
        while let Some(v) = self.step(&it)? {
            out.push(v);
            if out.len() > ITEMS {
                return Err(Stop::Limit("length of a sequence"));
            }
        }
        Ok(out)
    }

    /// Next element of a comprehension, as a value or a (key, value) tuple.
    pub(super) fn comp_next(&mut self, c: &mut Comp) -> Res<Option<V>> {
        let tree = self.progs[c.prog as usize].tree;
        let clauses: Vec<NodeId> = tree.with_role(c.node, Role::Child).collect();
        let mut fr = self.frame(c.prog, c.func, c.scope.clone(), c.this.clone());
        if !c.started {
            c.started = true;
            self.open_clause(&mut fr, c, &clauses)?;
        }
        while !c.stack.is_empty() {
            self.tick(1)?;
            let level = c.stack.len() - 1;
            let clause = clauses[level];
            let it = c.stack[level].clone();
            let next = self.step(&it)?;
            self.sides.insert((c.prog, clause, next.is_some()));
            let Some(v) = next else {
                c.stack.pop();
                continue;
            };
            let targets: Vec<NodeId> = tree.with_role(clause, Role::Target).collect();
            self.bind(&mut fr, &targets, v, true)?;
            let mut keep = true;
            for guard in tree.with_role(clause, Role::Guard) {
                let v = self.eval(&mut fr, guard)?;
                keep = self.truthy(&v)?;
                self.sides.insert((c.prog, guard, keep));
                if !keep {
                    break;
                }
            }
            if !keep {
                continue;
            }
            if c.stack.len() < clauses.len() {
                self.open_clause(&mut fr, c, &clauses)?;
                continue;
            }
            let Some(value) = tree.child(c.node, Role::Value) else { return Ok(None) };
            if let Some(key) = tree.child(c.node, Role::Key) {
                let k = self.eval(&mut fr, key)?;
                let v = self.eval(&mut fr, value)?;
                return Ok(Some(self.alloc(Obj::Tuple(vec![k, v]))?));
            }
            return Ok(Some(self.eval(&mut fr, value)?));
        }
        Ok(None)
    }

    pub(super) fn open_clause(&mut self, fr: &mut Frame, c: &mut Comp, clauses: &[NodeId]) -> Res<()> {
        let tree = self.progs[c.prog as usize].tree;
        let Some(clause) = clauses.get(c.stack.len()) else { return Ok(()) };
        let source = match tree.child(*clause, Role::Iter) {
            Some(iter) => self.eval(fr, iter)?,
            None => self.list(vec![V::Null])?,
        };
        let it = self.iter(&source)?;
        c.stack.push(it);
        Ok(())
    }
}
