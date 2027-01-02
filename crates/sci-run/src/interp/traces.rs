//! What a run leaves behind, in a form two runs can compare.
use super::*;

impl<'t> M<'t> {
    pub(super) fn wrote(&mut self, path: PathId, value: &V) -> Res<()> {
        let mut text = String::new();
        self.canon(value, &mut text, 0)?;
        let h = mix(self.world.hash(path), hash_str(&text));
        let old = self.run.writes.insert(path, (h, sci_uast::cut(&text, 41))).map_or(0, |(h, _)| h);
        self.run.written = self.run.written.wrapping_sub(old).wrapping_add(h);
        Ok(())
    }

    pub fn canon_args(&mut self, args: &Args) -> Res<String> {
        let mut out = String::new();
        for v in &args.pos {
            self.canon(v, &mut out, 0)?;
            out.push(',');
        }
        let mut named: Vec<(Rc<str>, V)> =
            args.named.iter().map(|(n, v)| (self.names.text(*n), v.clone())).collect();
        named.sort_by(|a, b| a.0.cmp(&b.0));
        for (n, v) in named {
            out.push_str(&n);
            out.push('=');
            self.canon(&v, &mut out, 0)?;
            out.push(',');
        }
        Ok(out)
    }

    /// Text that is equal for equal values, whatever run they come from.
    pub fn canon(&mut self, v: &V, out: &mut String, depth: u32) -> Res<()> {
        self.nested(|m| m.canon_in(v, out, depth))
    }

    pub(super) fn canon_in(&mut self, v: &V, out: &mut String, depth: u32) -> Res<()> {
        self.tick(1)?;
        if depth > 40 {
            return Err(Stop::Limit("depth of a value"));
        }
        if out.len() > 1 << 18 {
            return Err(Stop::Limit("size of a value"));
        }
        let v = self.look(v)?;
        match &v {
            V::Undef | V::Null => out.push_str("null"),
            V::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            V::Int(i) => out.push_str(&i.to_string()),
            V::Float(f) if *f == f.trunc() && f.abs() < 1e15 => out.push_str(&(*f as i128).to_string()),
            V::Float(f) => out.push_str(&format!("{f:?}")),
            V::Str(s) => out.push_str(&format!("{s:?}")),
            V::Bytes(b) => out.push_str(&format!("b{b:?}")),
            V::Lib(f) => out.push_str(&format!("lib:{f:?}")),
            V::Sym(id) => out.push_str(&format!("@{:016x}", self.world.hash(*id))),
            V::Ref(id) => match self.obj(*id).clone() {
                Obj::List(items) => self.canon_all("[", &items, "]", false, out, depth)?,
                Obj::Tuple(items) => {
                    let (a, b) = if self.cross { ("[", "]") } else { ("(", ")") };
                    // Only a tuple of one in Python is written with its comma.
                    let comma_one = !self.cross && self.progs.iter().any(|p| p.tree.lang == Lang::Python);
                    self.canon_all(a, &items, b, comma_one, out, depth)?
                }
                Obj::Set(items) => {
                    let texts = self.canon_each(&items, depth)?;
                    out.push_str(&format!("{{{}}}", texts.join(",")));
                }
                Obj::Map(items, _) => {
                    let mut texts = Vec::new();
                    for (k, v) in items {
                        let mut s = String::new();
                        self.canon(&k, &mut s, depth + 1)?;
                        s.push(':');
                        self.canon(&v, &mut s, depth + 1)?;
                        texts.push(s);
                    }
                    texts.sort();
                    out.push_str(&format!("map{{{}}}", texts.join(",")));
                }
                Obj::Object(class, fields) => {
                    out.push_str("object{");
                    if let Some(class) = class {
                        self.canon(&class, out, depth + 1)?;
                    }
                    let mut texts = Vec::new();
                    for (n, v) in fields {
                        let mut s = format!("|{}=", self.names.text(n));
                        self.canon(&v, &mut s, depth + 1)?;
                        texts.push(s);
                    }
                    texts.sort();
                    out.push_str(&texts.concat());
                    out.push('}');
                }
                Obj::Closure(c) => {
                    // Two closures are the same when they do the same.
                    let tree = self.progs[c.prog as usize].tree;
                    let n = tree.with_role(c.node, Role::Param).count() as u16;
                    let args = (0..n).map(|i| V::Sym(self.path(P::Param(200 + depth as u16 * 8 + i)))).collect();
                    out.push_str(&format!("fn/{n}:"));
                    match self.call(&v, Args::of(args)) {
                        Ok(v) => self.canon(&v, out, depth + 8)?,
                        Err(Stop::Raise(r)) => {
                            self.said(&r.value);
                            out.push_str(&format!("raise {}", r.ty));
                        }
                        Err(e) => return Err(e),
                    }
                }
                Obj::Bound(v, n) => {
                    out.push_str("bound ");
                    self.canon(&v, out, depth + 1)?;
                    out.push_str(&format!(".{}", self.names.text(n)));
                }
                Obj::Partial(f, args, named) => {
                    out.push_str("partial ");
                    self.canon(&f, out, depth + 1)?;
                    let text = self.canon_args(&Args { pos: args, named })?;
                    out.push_str(&text);
                }
                Obj::Iter(_) => {
                    let items = self.drain(&v)?;
                    self.canon_all("iter[", &items, "]", false, out, depth)?;
                }
                Obj::Range(a, b, c) => out.push_str(&format!("range({a},{b},{c})")),
                Obj::Slice(a, b, c) => self.canon_all("slice(", &[a, b, c], ")", false, out, depth)?,
                Obj::Exc(ty, args) if &*ty == "Err" => {
                    out.push_str("Err");
                    self.canon_all("(", &args, ")", false, out, depth)?;
                }
                Obj::Exc(ty, args) => {
                    let mut said = String::new();
                    self.canon_all("", &args, "", false, &mut said, depth)?;
                    self.run.said.insert(said);
                    out.push_str(&format!("exception {ty}"));
                }
                Obj::Frac(1.., 1) | Obj::Frac(..=0, 1) => {
                    if let Obj::Frac(n, _) = self.obj(*id) {
                        out.push_str(&n.to_string());
                    }
                }
                Obj::Frac(n, d) => out.push_str(&format!("{n}/{d}")),
                Obj::Regex(r) => out.push_str(&format!("regex({:?})", r.source)),
                Obj::Match(s, g, _) => out.push_str(&format!("match({s:?},{g:?})")),
            },
        }
        Ok(())
    }

    pub(super) fn canon_all(&mut self, open: &str, items: &[V], close: &str, comma_one: bool, out: &mut String, depth: u32) -> Res<()> {
        out.push_str(open);
        for (i, v) in items.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            self.canon(v, out, depth + 1)?;
        }
        if comma_one && items.len() == 1 {
            out.push(',');
        }
        out.push_str(close);
        Ok(())
    }

    pub(super) fn canon_each(&mut self, items: &[V], depth: u32) -> Res<Vec<String>> {
        let mut texts = Vec::new();
        for v in items {
            let mut s = String::new();
            self.canon(v, &mut s, depth + 1)?;
            texts.push(s);
        }
        texts.sort();
        texts.dedup();
        Ok(texts)
    }

    /// Keep what the error raised says beside its type.
    pub fn said(&mut self, v: &V) {
        let mut text = String::new();
        if self.canon(v, &mut text, 0).is_ok() {
            self.run.said.insert(text);
        }
    }

    /// Final value of everything this run changed and the caller can see.
    pub fn finish(&mut self) -> Res<()> {
        for i in 0..self.run.heap.len() {
            let slot = &self.run.heap[i];
            if let (true, Some(path)) = (slot.dirty, slot.origin) {
                self.wrote(path, &V::Ref(i as Id))?;
            }
        }
        Ok(())
    }

    /// Hash this run gives to `path`, written or not.
    pub fn state(&mut self, path: PathId) -> Res<u64> {
        if let Some((h, _)) = self.run.writes.get(&path) {
            return Ok(*h);
        }
        let mut text = String::new();
        self.canon(&V::Sym(path), &mut text, 0)?;
        Ok(mix(self.world.hash(path), hash_str(&text)))
    }

    /// A function nobody knows: the answer depends on the callee, the
    /// arguments and the effects so far, and on nothing else.
    pub fn ask(&mut self, callee: PathId, args: Args, discard: bool, site: NodeId) -> Res<V> {
        self.run.calls += 1;
        self.asked();
        let text = self.canon_args(&args)?;
        let hash = hash_str(&text);
        self.world.text(hash, text.trim_end_matches(','));
        // The same question asked again and again must get another answer in
        // the end, or `while match(X)` never stops.
        let seen = self.run.sites.entry((site, mix(self.world.hash(callee), hash))).or_default();
        *seen += 1;
        let turn = (*seen - 1) / 6;
        let state = self.epoch(callee) * 64 + turn;
        let path = self.path(P::Call(callee, hash, state));
        if discard {
            self.run.events.push(format!("{:016x}({text})#{:x}", self.world.hash(callee), self.run.written));
            self.effect(callee);
            for v in &args.pos {
                if let V::Sym(id) = v {
                    self.effect(*id);
                }
            }
        } else {
            self.run.asked.insert(self.world.hash(path), path);
        }
        if !self.world.raised.is_empty() && self.world.roll(path, 5).is_multiple_of(8) {
            let n = self.world.roll(path, 6) as usize % self.world.raised.len();
            let ty = self.world.raised[n].clone();
            let name = self.names.id(&ty);
            let value = V::Sym(self.path(P::Exc(name)));
            return Err(Stop::Raise(Raise { ty, value, domain: false }));
        }
        Ok(V::Sym(path))
    }
}
