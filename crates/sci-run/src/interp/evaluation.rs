//! Expressions.
use super::*;

impl<'t> M<'t> {
    pub fn eval(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || self.eval_node(fr, n))
    }

    pub(super) fn real(&mut self, fr: &Frame, n: NodeId) {
        self.real.insert((fr.prog, n));
    }

    pub(super) fn eval_node(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        self.tick(1)?;
        self.seen(fr.prog, n);
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        self.run.at = (fr.prog, n);
        if fr.prog == 0 && !self.holes.is_empty() {
            if let Some(Hole::Value(other)) = self.holes.get(&n).copied() {
                if self.progs.len() > 2 {
                    return self.there(fr, |m, fr| m.eval(fr, other));
                }
                let mut there = self.frame(1, 0, Scope::new(None, true), fr.this.clone());
                let rules = std::mem::replace(&mut self.r, self.progs[1].rules);
                let v = self.eval(&mut there, other);
                self.r = rules;
                return v;
            }
        }
        match node.kind {
            Kind::Literal => self.literal(fr.prog, n),
            Kind::Name => {
                let name = self.sym(fr.prog, n);
                self.lookup(fr, name)
            }
            Kind::This => match &fr.this {
                Some(v) => Ok(v.clone()),
                None => Ok(V::Sym(self.path(P::This))),
            },
            Kind::Super => Ok(V::Sym(self.global("super"))),
            Kind::Template => self.template(fr, n),
            Kind::Call => self.eval_call(fr, n, false),
            Kind::Member => {
                let name = match self.holes.get(&n).copied() {
                    Some(Hole::Attribute(other)) if fr.prog == 0 => self.sym(1, other),
                    _ => self.sym(fr.prog, n),
                };
                let Some(object) = tree.child(n, Role::Object) else {
                    // `.none`, `.red`
                    if tree.lang == Lang::Swift {
                        return Ok(if tree.name(n) == "none" { V::Null } else { V::Sym(self.global(&format!(".{}", tree.name(n)))) });
                    }
                    return self.lookup(fr, name);
                };
                if self.swift_own(fr, object) {
                    return self.lookup_own(fr.prog, name);
                }
                if node.is(flag::LAMBDA) {
                    return self.referred(fr, object, name);
                }
                let v = self.eval(fr, object)?;
                if node.is(flag::OPTIONAL) && self.null_test(&v)? {
                    return Ok(if self.r.overflow == Overflow::Double { V::Undef } else { V::Null });
                }
                self.attr(&v, name)
            }
            Kind::Index => {
                let Some(object) = tree.child(n, Role::Object) else { return self.fail(Fail::Type) };
                let v = self.eval(fr, object)?;
                self.real(fr, n);
                let keys: Vec<NodeId> = tree.with_role(n, Role::Index).collect();
                if let [one] = keys[..] {
                    let k = tree.node(one).kind;
                    if matches!(k, Kind::Slice | Kind::Range) {
                        let mut part = |m: &mut Self, role| match tree.child(one, role) {
                            Some(e) => m.eval(fr, e),
                            None => Ok(V::Null),
                        };
                        let (lo, mut hi, step) = (part(self, Role::Lo)?, part(self, Role::Hi)?, part(self, Role::Step)?);
                        if tree.node(one).is(flag::INCLUSIVE) && !hi.is_null() {
                            hi = match self.binary(Op::Add, &hi, &V::Int(1))? {
                                V::Int(0) => V::Null,
                                v => v,
                            };
                        }
                        return self.slice(&v, &lo, &hi, &step);
                    }
                    let key = self.eval(fr, one)?;
                    if node.is(flag::OPTIONAL) && self.null_test(&v)? {
                        return Ok(V::Undef);
                    }
                    return self.index(&v, &key);
                }
                if let Some(v) = self.swift_default(fr, n, &keys, &v)? {
                    return Ok(v);
                }
                let mut all = Vec::new();
                for key in keys {
                    all.push(self.eval(fr, key)?);
                }
                let key = self.alloc(Obj::Tuple(all))?;
                self.index(&v, &key)
            }
            Kind::Slice => {
                let mut parts = Vec::new();
                for role in [Role::Lo, Role::Hi, Role::Step] {
                    parts.push(match tree.child(n, role) {
                        Some(e) => self.eval(fr, e)?,
                        None => V::Null,
                    });
                }
                self.alloc(Obj::Slice(parts[0].clone(), parts[1].clone(), parts[2].clone()))
            }
            Kind::Binary => self.eval_binary(fr, n, node.op),
            Kind::Unary => self.eval_unary(fr, n, node.op),
            Kind::If => match self.exec(fr, n)? {
                Flow::Next(v) => Ok(v),
                flow => Err(Stop::Jump(Box::new(flow))),
            },
            Kind::List => {
                let items = self.items(fr, n)?;
                self.list(items)
            }
            Kind::Tuple => {
                let items = self.items(fr, n)?;
                self.alloc(Obj::Tuple(items))
            }
            Kind::Set => {
                let mut out: Vec<V> = Vec::new();
                for v in self.items(fr, n)? {
                    if !self.has(&out, &v)? {
                        out.push(v);
                    }
                }
                self.alloc(Obj::Set(out))
            }
            Kind::Map | Kind::Composite => self.eval_map(fr, n),
            Kind::Comp => {
                self.real(fr, n);
                let scope = Scope::new(Some(fr.scope.clone()), false);
                let comp = Comp {
                    prog: fr.prog,
                    node: n,
                    scope,
                    func: fr.func,
                    this: fr.this.clone(),
                    stack: Vec::new(),
                    started: false,
                };
                let it = self.alloc(Obj::Iter(Iter::Comp(Box::new(comp))))?;
                match node.op {
                    Op::Generator => Ok(it),
                    Op::SetOf => self.lib(F::TSet, Args::of(vec![it]), n),
                    Op::MapOf => self.lib(F::TDict, Args::of(vec![it]), n),
                    _ => self.lib(F::TList, Args::of(vec![it]), n),
                }
            }
            Kind::Range => {
                if let Some(v) = self.letters_between(fr, n)? {
                    return Ok(v);
                }
                let mut ends = Vec::new();
                for role in [Role::Lo, Role::Hi, Role::Step] {
                    ends.push(match tree.child(n, role) {
                        Some(e) => {
                            let v = self.eval(fr, e)?;
                            self.need(&v, kind::INT, kind::INT)?
                        }
                        None => V::Null,
                    });
                }
                let step = if let V::Int(s) = ends[2] { s } else { 1 };
                match (&ends[0], &ends[1]) {
                    (V::Int(a), V::Int(b)) if step != 0 => {
                        self.alloc(Obj::Range(*a, b + node.is(flag::INCLUSIVE) as i128, step))
                    }
                    (V::Int(a), V::Null) => self.alloc(Obj::Iter(Iter::Count(*a, step))),
                    _ => self.fail(Fail::Type),
                }
            }
            Kind::Cast => {
                let Some(value) = tree.child(n, Role::Value) else { return Ok(V::Null) };
                let v = self.eval(fr, value)?;
                let ty = tree.child(n, Role::Type).map_or("", |t| tree.name(t));
                let k = self.progs[fr.prog as usize].ty(ty).hint.kinds;
                if tree.lang == Lang::Swift && node.is(flag::OPTIONAL) {
                    if self.look(&v)?.is_null() {
                        return Ok(V::Null);
                    }
                    let ty = self.type_value(fr.prog, ty)?;
                    return Ok(if self.instance(&v, &ty)? { v } else { V::Null });
                }
                let kept = self.look(&v)?;
                if tree.lang == Lang::Go {
                    match (&kept, k) {
                        (V::Str(s), kind::LIST) => {
                            let runes = ty.contains("rune");
                            let items = if runes { s.chars().map(|c| V::Int(c as i128)).collect() } else { s.bytes().map(|b| V::Int(b as i128)).collect() };
                            return self.list(items);
                        }
                        (V::Int(i), kind::STR) => return Ok(V::str(&char::from_u32(*i as u32).unwrap_or('\u{fffd}').to_string())),
                        (V::Ref(_), kind::STR) if self.kind(&kept) == kind::LIST => {
                            let mut out = String::new();
                            for c in self.drain(&kept)? {
                                match self.look(&c)? {
                                    V::Int(i) => out.push(char::from_u32(i as u32).unwrap_or('\u{fffd}')),
                                    _ => return self.fail(Fail::Type),
                                }
                            }
                            return self.string(out);
                        }
                        _ => {}
                    }
                }
                Ok(match kept {
                    V::Float(f) if k == kind::INT => V::Int(f as i128),
                    V::Int(i) if k & kind::FLOAT != 0 && k & kind::INT == 0 => V::Float(i as f64),
                    V::Bool(b) if k == kind::INT => V::Int(b as i128),
                    _ => v,
                })
            }
            Kind::Function => {
                let c = Closure { prog: fr.prog, node: n, scope: fr.scope.clone(), this: fr.this.clone() };
                self.alloc(Obj::Closure(c))
            }
            Kind::Spread => {
                let Some(inner) = tree.child(n, Role::Value) else { return Ok(V::Null) };
                let v = self.eval(fr, inner)?;
                let callee = self.global("*");
                self.ask(callee, Args::of(vec![v]), false, n)
            }
            Kind::NamedArg | Kind::Item | Kind::YieldFrom | Kind::Yield => self.eval_yield(fr, n),
            Kind::Type => {
                let name = self.sym(fr.prog, n);
                self.module_name(fr.prog, name)
            }
            Kind::Let if tree.lang == Lang::Swift => self.swift_let(fr, n),
            // `if let Some(x) = y`
            Kind::Let if tree.lang == Lang::Rust => {
                let (Some(pattern), Some(value)) = (tree.child(n, Role::Target), tree.child(n, Role::Value)) else { return Ok(V::Null) };
                let v = self.eval(fr, value)?;
                self.matches(fr, pattern, &v).map(V::Bool)
            }
            Kind::Assign | Kind::Let => {
                self.exec(fr, n)?;
                // The value of `a = b`, `(x := y)`, `n += 1`.
                match tree.child(n, Role::Target) {
                    Some(t) => self.eval(fr, t),
                    None => Ok(V::Null),
                }
            }
            Kind::Opaque | Kind::Unread => {
                Err(Stop::Unsupported(format!("syntax {}", tree.name(n))))
            }
            _ => match self.exec(fr, n)? {
                Flow::Next(v) => Ok(v),
                flow => Err(Stop::Jump(Box::new(flow))),
            },
        }
    }

    /// `'a'..'z'`
    fn letters_between(&mut self, fr: &Frame, n: NodeId) -> Res<Option<V>> {
        let tree = self.progs[fr.prog as usize].tree;
        let end = |role| tree.child(n, role).filter(|e| tree.node(*e).op == Op::Char);
        let (Some(from), Some(to)) = (end(Role::Lo), end(Role::Hi)) else { return Ok(None) };
        let (V::Str(from), V::Str(to)) = (self.literal(fr.prog, from)?, self.literal(fr.prog, to)?) else { return Ok(None) };
        let (Some(from), Some(to)) = (from.chars().next(), to.chars().next()) else { return Ok(None) };
        let to = if tree.node(n).is(flag::INCLUSIVE) { to as u32 + 1 } else { to as u32 };
        let all = (from as u32..to).filter_map(char::from_u32).map(|c| V::str(&c.to_string())).collect();
        self.list(all).map(Some)
    }

    pub(super) fn eval_yield(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        let mut values = Vec::new();
        for v in tree.with_role(n, Role::Value) {
            values.push(self.eval(fr, v)?);
        }
        let v = match values.len() {
            0 => V::Null,
            1 => values.remove(0),
            _ => self.alloc(Obj::Tuple(values.clone()))?,
        };
        if !matches!(node.kind, Kind::Yield | Kind::YieldFrom) {
            return Ok(v);
        }
        if self.r.lang == Lang::Ruby {
            // `yield` calls the block: unknown, but the same for both.
            let block = self.global("<block>");
            let pos = if values.is_empty() { vec![v] } else { values };
            return self.ask(block, Args::of(pos), false, n);
        }
        let new = if node.kind == Kind::YieldFrom { self.drain(&v)? } else { vec![v] };
        if let Some(yields) = &mut fr.yields {
            yields.extend(new);
            if yields.len() >= YIELDS {
                return Err(Stop::Limit("length of a generator"));
            }
        }
        Ok(V::Null)
    }

    pub(super) fn literal(&mut self, prog: u8, n: NodeId) -> Res<V> {
        if let Some(v) = self.progs[prog as usize].lits.get(&n) {
            return Ok(v.clone());
        }
        let (tree, rules) = (self.progs[prog as usize].tree, self.progs[prog as usize].rules);
        let node = tree.node(n);
        let text = tree.text(node.sym);
        let v = match text::literal(node.op, text, tree.lang, rules.char_is_int) {
            Some(V::Float(f)) => self.float(f),
            Some(v) => v,
            None if matches!(node.op, Op::Regex | Op::Symbol) => {
                let regex = self.global("<literal>");
                self.world.text(hash_str(text), text);
                V::Sym(self.path(P::Item(regex, hash_str(text), 0)))
            }
            None => return Err(Stop::Unsupported(format!("literal {}", sci_uast::cut(text, 21)))),
        };
        self.progs[prog as usize].lits.insert(n, v.clone());
        Ok(v)
    }

    pub(super) fn template(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let parts: Vec<NodeId> = tree.with_role(n, Role::Part).collect();
        let pieces = match self.holes.get(&n).copied() {
            Some(Hole::Template(other)) if fr.prog == 0 => self.pieces(1, other),
            _ => self.pieces(fr.prog, n),
        };
        let mut out = String::new();
        let mut used = 0;
        for piece in pieces.iter() {
            match piece {
                Piece::Text(t) => out.push_str(t),
                Piece::Hole(i, conv, spec) => {
                    let Some(part) = parts.get(*i) else { continue };
                    let v = self.eval(fr, *part)?;
                    used = used.max(i + 1);
                    let mut spec = spec.to_string();
                    while spec.contains('\u{1}') {
                        let Some(width) = parts.get(used) else { break };
                        let width = self.eval(fr, *width)?;
                        let width = self.text(&width)?;
                        spec = spec.replacen('\u{1}', &width, 1);
                        used += 1;
                    }
                    let text = if *conv == Some('r') { self.repr(&v, 0)? } else { self.text(&v)? };
                    let v = if conv.is_some() { V::Null } else { self.look(&v)? };
                    match text::padded(&v, text, &spec) {
                        Some(text) => out.push_str(&text),
                        None => {
                            // Unknown format: a function of the value and the format.
                            let callee = self.global("format");
                            let v = self.ask(callee, Args::of(vec![v, V::str(&spec)]), false, n)?;
                            let text = self.text(&v)?;
                            out.push_str(&text);
                        }
                    }
                }
            }
        }
        if used < parts.len() {
            // Text not understood (a regex, a tag): a function of it and of its holes.
            let (tree, n) = match self.holes.get(&n).copied() {
                Some(Hole::Template(other)) if fr.prog == 0 => (self.progs[1].tree, other),
                _ => (tree, n),
            };
            let (mut around, mut from) = (String::new(), 0);
            let text = tree.name(n);
            for p in tree.with_role(n, Role::Part).map(|p| tree.node(p)) {
                let start = tree.node(n).start;
                around.push_str(text.get(from..p.start.saturating_sub(start) as usize).unwrap_or(text));
                around.push('\0');
                from = p.end.saturating_sub(start) as usize;
            }
            around.push_str(text.get(from..).unwrap_or(text));
            let mut args = vec![V::str(&around)];
            for part in parts {
                args.push(self.eval(fr, part)?);
            }
            let callee = self.global("<template>");
            return self.ask(callee, Args::of(args), false, n);
        }
        self.string(out)
    }

    pub(super) fn pieces(&mut self, prog: u8, n: NodeId) -> Rc<[Piece]> {
        let p = &mut self.progs[prog as usize];
        let tree = p.tree;
        p.pieces
            .entry(n)
            .or_insert_with(|| {
                let node = tree.node(n);
                let holes: Vec<(usize, usize)> = tree
                    .with_role(n, Role::Part)
                    .map(|p| tree.node(p))
                    .map(|p| (p.start.saturating_sub(node.start) as usize, p.end.saturating_sub(node.start) as usize))
                    .collect();
                text::template(tree.text(node.sym), &holes, tree.lang).into()
            })
            .clone()
    }

    /// Values of the children, spreads opened.
    pub(super) fn items(&mut self, fr: &mut Frame, n: NodeId) -> Res<Vec<V>> {
        let tree = self.progs[fr.prog as usize].tree;
        let mut out = Vec::new();
        for child in tree.children(n) {
            if tree.node(child).kind == Kind::Spread {
                let Some(inner) = tree.child(child, Role::Value) else { continue };
                let v = self.eval(fr, inner)?;
                out.extend(self.drain(&v)?);
            } else {
                out.push(self.eval(fr, child)?);
            }
        }
        Ok(out)
    }

    pub(super) fn eval_map(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let node = *tree.node(n);
        let js = matches!(tree.lang, Lang::JavaScript | Lang::TypeScript);
        let class = match tree.child(n, Role::Type) {
            Some(ty) => {
                let ty = tree.name(ty);
                let k = self.progs[fr.prog as usize].ty(ty).hint.kinds;
                match k {
                    kind::LIST | kind::MAP | kind::SET => return self.typed_literal(fr, n, k),
                    _ => Some(self.type_value(fr.prog, ty)?),
                }
            }
            None => None,
        };
        let object = node.kind == Kind::Composite || js;
        let known = match tree.child(n, Role::Type) {
            Some(ty) => self.struct_fields(fr.prog, ty),
            None => self.run.elided.clone(),
        };
        let mut fields: Vec<(Name, V)> = Vec::new();
        let map = self.alloc(Obj::Map(vec![], None))?;
        let V::Ref(id) = map else { return Ok(map) };
        for entry in tree.children(n) {
            let e = *tree.node(entry);
            match e.kind {
                Kind::Type => {}
                Kind::Entry => {
                    let Some(value) = tree.child(entry, Role::Value) else { continue };
                    let key = tree.child(entry, Role::Key);
                    if object {
                        let name = match key {
                            Some(key) if e.sym == NONE => {
                                let k = self.eval(fr, key)?;
                                let k = self.text(&k)?;
                                self.names.id(&k)
                            }
                            _ => self.sym(fr.prog, entry),
                        };
                        let v = self.eval(fr, value)?;
                        fields.retain(|(n, _)| *n != name);
                        fields.push((name, v));
                        continue;
                    }
                    let key = match key {
                        Some(key) => self.eval(fr, key)?,
                        None => V::Str(tree.text(e.sym).into()),
                    };
                    let v = self.eval(fr, value)?;
                    self.put(id, key, v)?;
                }
                Kind::Spread => {
                    let Some(inner) = tree.child(entry, Role::Value) else { continue };
                    let v = self.eval(fr, inner)?;
                    if object {
                        let c = self.look(&v)?;
                        if c.is_null() {
                            continue;
                        }
                        let more = match &c {
                            V::Ref(r) => match self.obj(*r).clone() {
                                Obj::Object(_, more) => Some(more),
                                _ => None,
                            },
                            _ => None,
                        };
                        let Some(more) = more else {
                            // Kept whole, at its place: it hides what is before it.
                            let name = self.names.id(&format!("...{}", fields.len()));
                            fields.push((name, v));
                            continue;
                        };
                        self.spread(more.len());
                        for (n, v) in more {
                            fields.retain(|(m, _)| *m != n);
                            fields.push((n, v));
                        }
                        continue;
                    }
                    self.lib(F::Update, Args::of(vec![map.clone(), v]), n)?;
                }
                Kind::Function => {
                    let name = self.sym(fr.prog, entry);
                    let v = self.eval(fr, entry)?;
                    fields.push((name, v));
                }
                _ => {
                    let name = match known.as_ref().and_then(|k| k.get(fields.len())) {
                        Some(name) => *name,
                        None => self.names.id(&fields.len().to_string()),
                    };
                    let v = self.eval(fr, entry)?;
                    fields.push((name, v));
                }
            }
        }
        if object {
            return self.alloc(Obj::Object(class, fields));
        }
        Ok(map)
    }

    pub(super) fn struct_fields(&mut self, prog: u8, ty: NodeId) -> Option<Rc<[Name]>> {
        let tree = self.progs[prog as usize].tree;
        let last = tree.name(ty).rsplit([']', '*', '&', '.', ':']).next().unwrap_or("");
        let named = self.names.id(last);
        // Declared here, or written in place.
        let body = match self.progs[prog as usize].classes.get(&named) {
            Some(class) => tree.child(*class, Role::Body)?,
            None => tree.subtree(ty).find(|t| tree.children(*t).any(|c| tree.node(c).kind == Kind::Let))?,
        };
        let fields = fields_of(tree, body);
        Some(fields.into_iter().map(|f| self.sym(prog, f)).collect())
    }

    /// `Shape::Circle` as the expression of the same name.
    pub(super) fn type_value(&mut self, prog: u8, text: &str) -> Res<V> {
        let text = text.replace("::", ".");
        let mut parts = text.split('.');
        let first = self.names.id(parts.next().unwrap_or(""));
        let mut v = self.module_name(prog, first)?;
        for part in parts {
            let part = self.names.id(part);
            v = self.attr(&v, part)?;
        }
        Ok(v)
    }

    pub(super) fn typed_literal(&mut self, fr: &mut Frame, n: NodeId, k: u16) -> Res<V> {
        let fields = self.progs[fr.prog as usize].tree.child(n, Role::Type).and_then(|t| self.struct_fields(fr.prog, t));
        let outer = std::mem::replace(&mut self.run.elided, fields);
        let out = self.typed_items(fr, n, k);
        self.run.elided = outer;
        out
    }

    pub(super) fn typed_items(&mut self, fr: &mut Frame, n: NodeId, k: u16) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let zero = tree.child(n, Role::Type).and_then(|t| crate::more::zero(&self.progs[fr.prog as usize].ty(tree.name(t))));
        let map = self.alloc(if k == kind::MAP { Obj::Map(vec![], zero.filter(|_| tree.lang == Lang::Go)) } else { Obj::List(vec![]) })?;
        let V::Ref(id) = map else { return Ok(map) };
        for entry in tree.with_role(n, Role::Child) {
            if tree.node(entry).kind == Kind::Entry && k == kind::MAP {
                let key = match tree.child(entry, Role::Key) {
                    Some(key) => self.eval(fr, key)?,
                    None => V::str(tree.name(entry)),
                };
                let Some(value) = tree.child(entry, Role::Value) else { continue };
                let v = self.eval(fr, value)?;
                self.put(id, key, v)?;
            } else {
                let v = self.eval(fr, entry)?;
                self.lib(F::Push, Args::of(vec![map.clone(), v]), 0)?;
            }
        }
        if k == kind::SET {
            return self.lib(F::TSet, Args::of(vec![map]), n);
        }
        Ok(map)
    }

    pub(super) fn eval_binary(&mut self, fr: &mut Frame, n: NodeId, op: Op) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let (Some(l), Some(r)) = (tree.child(n, Role::Left), tree.child(n, Role::Right)) else {
            return self.fail(Fail::Type);
        };
        if let (Lang::Cpp, Op::Eq | Op::Ne) = (tree.lang, op) {
            if let Some((list, x)) = crate::more::std_find(tree, l, r) {
                let args = Args::of(vec![self.eval(fr, list)?, self.eval(fr, x)?]);
                let found = self.lib(F::Contains, args, n)?;
                let yes = self.truthy(&found)? == (op == Op::Ne);
                self.sides.insert((fr.prog, n, yes));
                return Ok(V::Bool(yes));
            }
        }
        let a = self.eval(fr, l)?;
        if matches!(op, Op::And | Op::Or | Op::Nullish) {
            let stop = match op {
                Op::And => !self.truthy(&a)?,
                Op::Or => self.truthy(&a)?,
                _ => !self.swift_null(tree, l, &a)?,
            };
            self.sides.insert((fr.prog, n, stop));
            let v = if stop { a } else { self.eval(fr, r)? };
            return if self.r.logic_value || op == Op::Nullish { Ok(v) } else { Ok(V::Bool(self.truthy(&v)?)) };
        }
        let b = self.eval(fr, r)?;
        self.real(fr, n);
        if crate::jvm::is(tree.lang) {
            if let Some(v) = self.jvm_operator(op, (&a, tree.node(l).op), (&b, tree.node(r).op))? {
                return Ok(v);
            }
        }
        if op == Op::Shl && self.r.lang == Lang::Ruby && self.unknown(&a).is_none() && matches!(self.look(&a)?, V::Str(_)) {
            let new = self.binary(Op::Add, &a, &b)?;
            self.assign(fr, l, new.clone(), false)?;
            return Ok(new);
        }
        // `a &+ b` never fails.
        let around = tree.lang == Lang::Swift && tree.name(n).starts_with('&');
        let before = self.r.overflow;
        if around {
            self.r.overflow = Overflow::Wrap(64);
        }
        let v = self.binary(op, &a, &b);
        self.r.overflow = before;
        let v = v?;
        if op.compares() {
            let yes = match &v {
                V::Bool(yes) => Some(*yes),
                V::Int(i) => Some(*i != 0),
                _ => None,
            };
            self.sides.extend(yes.map(|yes| (fr.prog, n, yes)));
        }
        Ok(v)
    }

    pub(super) fn eval_unary(&mut self, fr: &mut Frame, n: NodeId, op: Op) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let Some(value) = tree.child(n, Role::Value) else { return Ok(V::Null) };
        let v = self.eval(fr, value)?;
        match op {
            // One operator for both in Rust.
            Op::Not if self.r.lang == Lang::Rust && matches!(self.look(&v)?, V::Int(_)) => self.eval_not(&v),
            Op::Not => Ok(V::Bool(!self.truthy(&v)?)),
            Op::Try => {
                if let Some(e) = self.failure(&v)? {
                    let e = self.alloc(Obj::Exc("Err".into(), vec![e]))?;
                    return Err(Stop::Jump(Box::new(Flow::Return(e))));
                }
                if self.look(&v)?.is_null() {
                    return Err(Stop::Jump(Box::new(Flow::Return(V::Null))));
                }
                Ok(v)
            }
            Op::Neg => {
                self.real(fr, n);
                let v = self.need(&v, kind::NUM | kind::OBJ, kind::INT)?;
                match v {
                    V::Sym(_) => {
                        let callee = self.global("neg");
                        self.ask(callee, Args::of(vec![v]), false, n)
                    }
                    V::Float(f) => Ok(V::Float(-f)),
                    v => self.numeric(Op::Sub, &V::Int(0), &v),
                }
            }
            Op::Pos => match self.need(&v, kind::NUM | kind::OBJ, kind::INT)? {
                V::Str(s) if self.r.overflow == Overflow::Double => Ok(self.to_number(&s)),
                V::Bool(b) => Ok(V::Int(b as i128)),
                _ => Ok(v),
            },
            Op::BitNot => match self.need(&v, kind::NUM | kind::OBJ, kind::INT)? {
                V::Int(i) => Ok(V::Int(!i)),
                V::Bool(b) => Ok(V::Int(!(b as i128))),
                V::Sym(id) => {
                    let callee = self.global("~");
                    self.ask(callee, Args::of(vec![V::Sym(id)]), false, n)
                }
                _ => self.fail(Fail::Type),
            },
            Op::NonNull => {
                if self.look(&v)?.is_null() && matches!(self.r.lang, Lang::CSharp | Lang::Kotlin | Lang::Swift) {
                    return self.fail(Fail::Null);
                }
                Ok(v)
            }
            Op::Deref => {
                if self.look(&v)?.is_null() {
                    return self.fail(Fail::Null);
                }
                if matches!(self.r.lang, Lang::C | Lang::Cpp) && self.kind_at(&v)? & (kind::LIST | kind::STR) != 0 {
                    return self.index(&v, &V::Int(0));
                }
                Ok(v)
            }
            Op::Await | Op::Ref | Op::RefMut | Op::None => Ok(v),
            Op::Void => Ok(V::Undef),
            Op::TypeOf => {
                let c = self.look(&v)?;
                Ok(V::str(match self.kind(&c) {
                    kind::BOOL => "boolean",
                    kind::INT | kind::FLOAT => "number",
                    kind::STR => "string",
                    _ if matches!(c, V::Undef) => "undefined",
                    _ => match &c {
                        V::Ref(id) if matches!(self.obj(*id), Obj::Closure(_) | Obj::Bound(..)) => "function",
                        _ => "object",
                    },
                }))
            }
            Op::Defined => Ok(V::Bool(!self.null_test(&v)?)),
            // `for (k in o)`
            Op::In => {
                if self.kind_at(&v)? == kind::LIST {
                    let n = self.drain(&v)?.len();
                    return self.list((0..n).map(|i| V::str(&i.to_string())).collect());
                }
                self.lib(F::Keys, Args::of(vec![v]), n)
            }
            op => {
                let callee = self.global(op.word());
                self.ask(callee, Args::of(vec![v]), op == Op::Receive, n)
            }
        }
    }

    pub(super) fn eval_not(&mut self, v: &V) -> Res<V> {
        match self.look(v)? {
            V::Int(i) => Ok(V::Int(!i)),
            _ => self.fail(Fail::Type),
        }
    }

    pub fn to_number(&self, s: &str) -> V {
        let s = s.trim();
        if s.is_empty() {
            return V::Int(0);
        }
        s.parse::<f64>().map_or(V::Float(f64::NAN), |f| self.float(f))
    }

    pub(super) fn args(&mut self, fr: &mut Frame, n: NodeId) -> Res<Args> {
        let tree = self.progs[fr.prog as usize].tree;
        let mut args = Args::default();
        for arg in tree.with_role(n, Role::Arg) {
            let node = *tree.node(arg);
            match node.kind {
                Kind::NamedArg => {
                    let name = self.sym(fr.prog, arg);
                    let Some(value) = tree.child(arg, Role::Value) else { continue };
                    args.named.push((name, self.eval(fr, value)?));
                }
                Kind::Spread => {
                    let Some(value) = tree.child(arg, Role::Value) else { continue };
                    let v = self.eval(fr, value)?;
                    if node.op == Op::MapOf {
                        self.need(&v, kind::MAP, kind::MAP)?;
                        let c = self.look(&v)?;
                        if let V::Ref(id) = c {
                            if let Obj::Map(items, _) = self.obj(id).clone() {
                                for (k, v) in items {
                                    let k = self.text(&k)?;
                                    args.named.push((self.names.id(&k), v));
                                }
                                continue;
                            }
                        }
                        return self.fail(Fail::Type);
                    }
                    args.pos.extend(self.drain(&v)?);
                }
                Kind::Unary if node.op == Op::Ref && tree.lang == Lang::Ruby => {
                    // `&:size`
                    let Some(inner) = tree.child(arg, Role::Value) else { continue };
                    if tree.node(inner).op == Op::Symbol {
                        let name = V::str(tree.name(inner).trim_start_matches(':'));
                        args.pos.push(self.alloc(Obj::Partial(V::Lib(F::MethodCaller), vec![name], vec![]))?);
                    } else {
                        args.pos.push(self.eval(fr, inner)?);
                    }
                }
                _ => args.pos.push(self.eval(fr, arg)?),
            }
        }
        Ok(args)
    }

    pub(super) fn eval_call(&mut self, fr: &mut Frame, n: NodeId, discard: bool) -> Res<V> {
        let out = self.call_node(fr, n, discard);
        if matches!(&out, Err(Stop::Jump(flow)) if matches!(**flow, Flow::Break(_))) && self.r.lang == Lang::Ruby {
            return Ok(V::Null);
        }
        if let (Ok(V::Sym(id)), false) = (&out, self.run.blank.is_empty()) {
            if let P::Call(..) = self.world.node(*id) {
                self.filled(fr, n, *id)?;
            }
        }
        out
    }

    pub(super) fn call_node(&mut self, fr: &mut Frame, n: NodeId, discard: bool) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let Some(callee) = tree.child(n, Role::Callee) else { return self.fail(Fail::Type) };
        let c = *tree.node(callee);
        if let Some((f, list)) = crate::more::from_range(tree, n) {
            let list = self.eval(fr, list)?;
            return self.lib(f, Args::of(vec![list]), n);
        }
        if tree.node(n).is(flag::MACRO) {
            return self.eval_macro(fr, n, callee);
        }
        if tree.node(n).is(flag::NEW) {
            let f = if c.kind == Kind::Name { let name = self.sym(fr.prog, callee); self.module_name(fr.prog, name)? } else { self.eval(fr, callee)? };
            let args = self.args(fr, n)?;
            return match f {
                V::Lib(F::TList | F::TDict | F::TSet) => self.call_at(&f, args, discard, n),
                V::Sym(id) => {
                    if let Some(ty) = self.throwable(id) {
                        return self.alloc(Obj::Exc(ty, args.pos));
                    }
                    match self.construct(id, &args)? {
                        Some(v) => Ok(v),
                        None => self.ask(id, args, discard, n),
                    }
                }
                f => self.call_at(&f, args, discard, n),
            };
        }
        if tree.lang == Lang::Rust {
            if let Some((map, key)) = self.entry(fr, n, false)? {
                return self.index(&map, &key);
            }
        }
        if tree.lang == Lang::Swift && c.kind == Kind::Name {
            let name = self.sym(fr.prog, callee);
            if fr.scope.get(name).is_none() && !self.progs[fr.prog as usize].functions.contains_key(&name) && !self.progs[fr.prog as usize].methods.contains_key(&name) {
                let args = self.args(fr, n)?;
                if let Some(v) = self.swift_function(tree.name(callee), &args, n)? {
                    self.real(fr, n);
                    return Ok(v);
                }
                let mut f = self.lookup(fr, name)?;
                if matches!(f, V::Lib(_)) && !args.named.is_empty() {
                    f = V::Sym(self.global(tree.name(callee)));
                }
                if let V::Sym(id) = &f {
                    if let Some(v) = self.construct(*id, &args)? {
                        return Ok(v);
                    }
                }
                return self.call_at(&f, args, discard, n);
            }
        }
        if c.kind == Kind::Member && !tree.child(callee, Role::Object).is_some_and(|o| self.swift_own(fr, o)) {
            if let Some(object) = tree.child(callee, Role::Object) {
                let recv = self.eval(fr, object)?;
                let name = match self.holes.get(&callee).copied() {
                    Some(Hole::Attribute(other)) if fr.prog == 0 => self.sym(1, other),
                    _ => self.sym(fr.prog, callee),
                };
                if (c.is(flag::OPTIONAL) || tree.node(n).is(flag::OPTIONAL)) && self.null_test(&recv)? {
                    return Ok(if self.r.overflow == Overflow::Double { V::Undef } else { V::Null });
                }
                let args = self.args(fr, n)?;
                // Several definitions have this name: the receiver type
                // says which one this call takes, so run that one.
                if crate::dispatch::runs(tree.lang) {
                    if let Some((prog, def)) = self.settled(fr, n) {
                        let owner = self.progs[prog as usize].tree;
                        let is_static = owner.node(def).is(flag::STATIC);
                        let mut all = args;
                        if matches!(owner.lang, Lang::Rust | Lang::Go) && !is_static {
                            all.pos.insert(0, recv.clone());
                        }
                        let this = if is_static { None } else { Some(recv.clone()) };
                        let calls = self.run.calls;
                        let v = self.enter(&Closure { prog, node: def, scope: Scope::new(None, true), this }, all)?;
                        if self.run.calls == calls {
                            self.real(fr, n);
                        }
                        return Ok(v);
                    }
                }
                if tree.lang == Lang::Swift {
                    if let Some(v) = self.swift_changed(fr, object, &recv, name, &args)? {
                        return Ok(v);
                    }
                }
                if let Some(v) = self.text_change(fr, object, &recv, name, &args)? {
                    return Ok(v);
                }
                let calls = self.run.calls;
                let v = self.method(&recv, name, args, discard, n)?;
                let v = match tree.child(n, Role::Type) {
                    // `collect::<HashSet<_>>()`
                    Some(ty) if tree.lang == Lang::Rust => {
                        let k = self.progs[fr.prog as usize].ty(tree.name(ty)).hint.kinds;
                        self.gathered(v, k)?
                    }
                    _ => v,
                };
                if self.run.calls == calls {
                    self.real(fr, n);
                }
                return Ok(v);
            }
        }
        if let (Lang::Go, "make" | "new", Some(ty)) = (tree.lang, tree.name(callee), tree.child(n, Role::Arg)) {
            if tree.node(ty).kind == Kind::Type {
                return self.make(fr, n, ty);
            }
        }
        // Several definitions have this name: the argument types say
        // which one this call takes, so run that one.
        if c.kind == Kind::Name && crate::dispatch::runs(tree.lang) && fr.scope.get(self.sym(fr.prog, callee)).is_none() {
            if let Some((prog, def)) = self.settled(fr, n) {
                let args = self.args(fr, n)?;
                let is_static = self.progs[prog as usize].tree.node(def).is(flag::STATIC);
                let this = if is_static { None } else { fr.this.clone() };
                let calls = self.run.calls;
                let v = self.enter(&Closure { prog, node: def, scope: Scope::new(None, true), this }, args)?;
                if self.run.calls == calls {
                    self.real(fr, n);
                }
                return Ok(v);
            }
        }
        // `raise T(…)` and `T(…)` for exception types.
        let f = self.eval(fr, callee)?;
        let args = self.args(fr, n)?;
        if let V::Sym(id) = &f {
            if let Some(ty) = self.throwable(*id) {
                return self.alloc(Obj::Exc(ty, args.pos));
            }
            if let Some(v) = self.construct(*id, &args)? {
                return Ok(v);
            }
        }
        if tree.node(n).is(flag::OPTIONAL) && self.null_test(&f)? {
            return Ok(V::Undef);
        }
        let calls = self.run.calls;
        let v = self.call_at(&f, args, discard, n)?;
        if self.run.calls == calls {
            self.real(fr, n);
        }
        Ok(v)
    }

    /// `make([]T, n)`, `make(map[K]V)`, `new(T)`.
    pub(super) fn make(&mut self, fr: &mut Frame, n: NodeId, ty: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let written = tree.name(ty);
        let ty = self.progs[fr.prog as usize].ty(written);
        match ty.hint.kinds {
            kind::MAP => self.alloc(Obj::Map(vec![], crate::more::zero(&ty))),
            kind::LIST => {
                let zero = match ty.each.map_or(0, |t| t.hint.kinds) {
                    kind::STR => V::str(""),
                    kind::BOOL => V::Bool(false),
                    k if k & kind::NUM != 0 => V::Int(0),
                    _ => V::Null,
                };
                let size = match tree.with_role(n, Role::Arg).nth(1) {
                    Some(size) => {
                        let v = self.eval(fr, size)?;
                        self.need(&v, kind::INT, kind::INT)?
                    }
                    None => V::Int(0),
                };
                let V::Int(size) = size else { return self.fail(Fail::Type) };
                self.room(size, 32)?;
                self.list(vec![zero; size.max(0) as usize])
            }
            _ => {
                let class = V::Sym(self.global(written));
                self.alloc(Obj::Object(Some(class), vec![]))
            }
        }
    }

    /// Text that changes in place: the variable gets the new text.
    pub(super) fn text_change(&mut self, fr: &mut Frame, object: NodeId, recv: &V, name: Name, args: &Args) -> Res<Option<V>> {
        if !matches!(self.r.lang, Lang::Rust | Lang::Cpp | Lang::Ruby) || self.unknown(recv).is_some() {
            return Ok(None);
        }
        let name = self.names.text(name);
        let grows = matches!(&*name, "push" | "push_str" | "push_back" | "append" | "concat");
        if !grows && !matches!(&*name, "pop" | "pop_back" | "clear" | "insert" | "insert_str" | "extend") {
            return Ok(None);
        }
        if &*name == "extend" && self.r.lang != Lang::Rust {
            return Ok(None);
        }
        let V::Str(old) = self.look(recv)? else { return Ok(None) };
        let (new, out) = if grows {
            let Some(more) = args.pos.first() else { return Ok(None) };
            let before = self.before();
            let new = self.binary(Op::Add, &V::Str(old), more)?;
            self.in_place(before);
            (new.clone(), if self.r.lang == Lang::Ruby { new } else { V::Null })
        } else if matches!(&*name, "insert" | "insert_str") {
            // `insert(at, ch)`: at is a byte index, and must land on a character.
            if args.pos.len() != 2 {
                return Ok(None);
            }
            let V::Int(at) = self.look(&args.pos[0])? else { return Ok(None) };
            let Ok(at) = usize::try_from(at) else { return Ok(None) };
            let more = self.look(&args.pos[1])?;
            let text = match more {
                V::Int(n) => u32::try_from(n).ok().and_then(char::from_u32).map_or_else(String::new, |c| c.to_string()),
                ref v => self.text(v)?,
            };
            let mut rest = String::new();
            let mut placed = false;
            for (i, ch) in old.char_indices() {
                if i == at {
                    rest.push_str(&text);
                    placed = true;
                }
                rest.push(ch);
            }
            if at == old.len() {
                rest.push_str(&text);
                placed = true;
            }
            if !placed {
                return Ok(None);
            }
            let grown = V::Str(rest.into());
            let out = if self.r.lang == Lang::Ruby { grown.clone() } else { V::Null };
            (grown, out)
        } else if &*name == "extend" {
            let Some(more) = args.pos.first() else { return Ok(None) };
            let items = match self.drain(more) {
                Ok(v) => v,
                Err(e @ Stop::Restart) => return Err(e),
                Err(_) => return Ok(None),
            };
            let mut rest = old.to_string();
            for item in &items {
                rest.push_str(&self.text(item)?);
            }
            (V::Str(rest.into()), V::Null)
        } else if &*name == "clear" {
            (V::str(""), V::Null)
        } else {
            let mut rest = old.to_string();
            let last = rest.pop();
            (V::Str(rest.into()), last.map_or(V::Null, |c| V::str(&c.to_string())))
        };
        self.assign(fr, object, new, false)?;
        Ok(Some(out))
    }

    /// `collect` gives what its type asks for.
    pub(super) fn gathered(&mut self, v: V, k: u16) -> Res<V> {
        let (V::Ref(_), true) = (&v, self.kind_at(&v)? & (kind::LIST | kind::TUPLE | library::ITER) != 0) else { return Ok(v) };
        match k {
            kind::SET => self.lib(F::TSet, Args::of(vec![v]), 0),
            kind::MAP => self.lib(F::TDict, Args::of(vec![v]), 0),
            kind::STR => self.lib(F::JoinRev, Args::of(vec![v, V::str("")]), 0),
            _ => Ok(v),
        }
    }

    /// The error inside a Rust `Result` or the answer of an unknown call.
    pub(super) fn failure(&mut self, v: &V) -> Res<Option<V>> {
        match self.look(v)? {
            V::Ref(id) => Ok(match self.obj(id) {
                Obj::Exc(_, args) => Some(args.first().cloned().unwrap_or(V::Null)),
                _ => None,
            }),
            V::Sym(id) if matches!(self.world.node(id), P::Call(..)) && self.meter.is_none() && self.oracle(id, 0xe44, 30) => {
                let name = self.names.id("<error>");
                Ok(Some(V::Sym(self.path(P::Attr(id, name, 0)))))
            }
            _ => Ok(None),
        }
    }

    /// Methods of `Option` and `Result`, where they are not those of the value.
    pub(super) fn result_method(&mut self, recv: &V, name: &str, args: &Args) -> Res<Option<V>> {
        if !matches!(name, "is_ok" | "is_err" | "ok" | "err" | "map_err" | "ok_or" | "unwrap" | "expect" | "unwrap_or" | "unwrap_or_else"
            | "unwrap_or_default" | "and_then" | "map" | "ok_or_else" | "or_else")
        {
            return Ok(None);
        }
        let first = args.pos.first().cloned().unwrap_or(V::Null);
        let null = matches!(name, "ok_or" | "ok_or_else" | "unwrap_or" | "unwrap_or_else" | "or_else") && self.null_test(recv)?
            || self.look(recv)?.is_null();
        let error = if null { None } else { self.failure(recv)? };
        Ok(Some(match (name, error, null) {
            ("is_ok", e, _) => V::Bool(e.is_none()),
            ("is_err", e, _) => V::Bool(e.is_some()),
            ("ok", None, _) => recv.clone(),
            ("ok", ..) | ("err", None, _) => V::Null,
            ("err", Some(e), _) => e,
            ("map_err", Some(e), _) => {
                let e = self.call(&first, Args::of(vec![e]))?;
                self.alloc(Obj::Exc("Err".into(), vec![e]))?
            }
            ("map_err", ..) => recv.clone(),
            ("ok_or", _, true) => self.alloc(Obj::Exc("Err".into(), vec![first]))?,
            ("ok_or_else", _, true) => {
                let e = self.call(&first, Args::default())?;
                self.alloc(Obj::Exc("Err".into(), vec![e]))?
            }
            ("unwrap" | "expect", Some(_), _) | ("unwrap" | "expect", _, true) => return self.fail(Fail::Value),
            ("unwrap_or", Some(_), _) | ("unwrap_or", _, true) => first,
            ("unwrap_or_else" | "or_else", Some(e), _) => self.call(&first, Args::of(vec![e]))?,
            ("unwrap_or_else" | "or_else", _, true) => self.call(&first, Args::default())?,
            ("unwrap" | "expect" | "unwrap_or" | "unwrap_or_else" | "ok_or" | "ok_or_else" | "or_else", ..) => recv.clone(),
            // `map` on nothing or on an error passes it on.
            ("map" | "and_then", e, null) if null || e.is_some() => recv.clone(),
            ("map" | "and_then", ..) if self.kind_at(recv)? & (kind::NUM | kind::STR) != 0 => self.call(&first, Args::of(vec![recv.clone()]))?,
            _ => return Ok(None),
        }))
    }

    /// `map.entry(key).or_insert(value)`: the map and the key, the value put in.
    pub(super) fn entry(&mut self, fr: &mut Frame, n: NodeId, counts: bool) -> Res<Option<(V, V)>> {
        let tree = self.progs[fr.prog as usize].tree;
        let member = |n: NodeId, names: &[&str]| {
            let callee = tree.child(n, Role::Callee).filter(|c| tree.node(*c).kind == Kind::Member && names.contains(&tree.name(*c)));
            callee.and_then(|c| tree.child(c, Role::Object))
        };
        let Some(inner) = member(n, &["or_insert", "or_default", "or_insert_with"]) else { return Ok(None) };
        let (Some(map), Some(key)) = (member(inner, &["entry"]), tree.child(inner, Role::Arg)) else { return Ok(None) };
        let (map, key) = (self.eval(fr, map)?, self.eval(fr, key)?);
        let c = self.need(&map, kind::MAP, kind::MAP)?;
        if !self.contains(&c, &key)? {
            let new = match (tree.name(tree.child(n, Role::Callee).unwrap_or(n)), tree.child(n, Role::Arg)) {
                ("or_insert", Some(v)) => self.eval(fr, v)?,
                ("or_insert_with", Some(f)) => {
                    let f = self.eval(fr, f)?;
                    self.call(&f, Args::default())?
                }
                _ if counts => V::Int(0),
                _ => self.list(vec![])?,
            };
            self.set_index(&c, &key, new)?;
        }
        Ok(Some((c, key)))
    }

    pub(super) fn eval_macro(&mut self, fr: &mut Frame, n: NodeId, callee: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let name = tree.name(callee).trim_end_matches('!').to_owned();
        let mut args = self.args(fr, n)?;
        if let Some(V::Str(f)) = args.pos.first().cloned() {
            // `format!("{name}")`
            for hole in f.split('{').skip(1) {
                let word: String = hole.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if word.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                    let word = self.names.id(&word);
                    if !args.named.iter().any(|(n, _)| *n == word) {
                        let v = self.lookup(fr, word)?;
                        args.named.push((word, v));
                    }
                }
            }
        }
        match name.as_str() {
            "vec" => self.list(args.pos),
            "format" => {
                let Some(V::Str(f)) = args.pos.first().cloned() else {
                    return Err(Stop::Unsupported("format!".into()));
                };
                self.lib(F::Format, Args { pos: std::iter::once(V::Str(f)).chain(args.pos.into_iter().skip(1)).collect(), named: args.named }, n)
            }
            "panic" | "unreachable" | "todo" | "unimplemented" => self.fail(Fail::Value),
            // Not there in the program that is shipped: not an `assert`.
            "debug_assert" | "debug_assert_eq" | "debug_assert_ne" => Ok(V::Null),
            "assert" => {
                let ok = match args.pos.first() {
                    Some(v) => self.truthy(v)?,
                    None => true,
                };
                if ok { Ok(V::Null) } else { self.fail(Fail::Assert) }
            }
            "assert_eq" if args.pos.len() > 1 => {
                if self.eq(&args.pos[0], &args.pos[1])? { Ok(V::Null) } else { self.fail(Fail::Assert) }
            }
            _ => {
                let callee = self.global(&name);
                self.ask(callee, args, true, n)
            }
        }
    }
}
