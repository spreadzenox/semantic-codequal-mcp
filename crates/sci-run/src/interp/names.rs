//! Names: scopes, modules, attributes and items.
use super::*;

impl<'t> M<'t> {
    pub(super) fn frame(&self, prog: u8, func: NodeId, scope: Rc<Scope>, this: Option<V>) -> Frame {
        Frame { prog, func, scope, this, yields: None, raised: None }
    }

    pub(super) fn lookup(&mut self, fr: &Frame, name: Name) -> Res<V> {
        if let Some(v) = fr.scope.get(name) {
            return Ok(v);
        }
        let p = fr.prog as usize;
        if self.progs[p].rules.assign_local {
            let mut names = std::mem::take(&mut self.names);
            let locals = self.progs[p].locals(fr.func, &mut names);
            self.names = names;
            // Assigned later, or in a branch not taken.
            if locals.contains(&name) && self.progs[p].tree.node(fr.func).kind == Kind::Function {
                return self.fail(Fail::Unbound);
            }
        }
        self.module_name(fr.prog, name)
    }

    /// A name no function binds: this module, an import, the library, or the world.
    pub(super) fn module_name(&mut self, prog: u8, name: Name) -> Res<V> {
        if let Some(v) = self.run.globals.get(&name) {
            return Ok(v.clone());
        }
        let p = prog as usize;
        if let Some(func) = self.progs[p].functions.get(&name).copied() {
            return self.function(prog, func, name);
        }
        if let Some(id) = self.progs[p].consts.get(&name).copied() {
            let tree = self.progs[p].tree;
            if !self.progs[p].shared.contains(&name) && tree.node(id).size < 600 && !self.heavy.contains(&(prog, name)) {
                if let Some(value) = tree.child(id, Role::Value) {
                    let scope = Scope::new(None, true);
                    let mut fr = self.frame(prog, 0, scope, None);
                    let calls = self.run.asked.clone();
                    // Marked first: a constant that needs itself is unknown.
                    let path = self.path(P::Global(name));
                    self.run.globals.insert(name, V::Sym(path));
                    // The module paid for it, not the function that reads it.
                    let steps = std::mem::take(&mut self.run.steps);
                    let v = self.eval(&mut fr, value);
                    self.run.steps = steps;
                    self.run.asked = calls;
                    match v {
                        Ok(v) => {
                            self.run.globals.insert(name, v.clone());
                            return Ok(v);
                        }
                        Err(Stop::Restart) => return Err(Stop::Restart),
                        Err(e) => {
                            if matches!(e, Stop::Limit(_)) {
                                self.heavy.insert((prog, name));
                            }
                            return Ok(V::Sym(path));
                        }
                    }
                }
            }
        }
        let lang = self.progs[p].rules.lang;
        if matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Cpp | Lang::Ruby) {
            if let Some(func) = self.progs[p].methods.get(&name).copied() {
                return self.function(prog, func, name);
            }
        }
        let text = self.names.text(name);
        if let Some((module, member)) = self.progs[p].imports.get(&name).cloned() {
            if member.is_empty() || &*member == "*" {
                return Ok(V::Sym(self.global(&module)));
            }
            if let Some(f) = library::function(lang, &format!("{module}.{member}")) {
                return Ok(V::Lib(f));
            }
            let member = self.names.id(&member);
            // `from .helpers import f` where the other file is the one that defines `f`.
            let other = 1 - p.min(1);
            if let Some(func) = self.progs.get(other).and_then(|q| q.functions.get(&member)).copied() {
                return self.function(other as u8, func, member);
            }
            return Ok(V::Sym(self.path(P::Global(member))));
        }
        if let Some(f) = library::function(lang, &text) {
            return Ok(V::Lib(f));
        }
        Ok(V::Sym(self.path(P::Global(name))))
    }

    pub(super) fn function(&mut self, prog: u8, func: NodeId, name: Name) -> Res<V> {
        let p = prog as usize;
        if func == self.progs[p].root && !self.recursive {
            // Both call themselves: the same question.
            return Ok(V::Sym(self.global("<itself>")));
        }
        if self.inline {
            let scope = Scope::new(None, true);
            return self.alloc(Obj::Closure(Closure { prog, node: func, scope, this: None }));
        }
        self.run.local_call = true;
        let other = 1 - p.min(1);
        let clash = self.progs.get(other).is_some_and(|q| {
            !std::ptr::eq(q.tree, self.progs[p].tree)
                && q.functions.get(&name).is_some_and(|g| q.tree.dump(*g) != self.progs[p].tree.dump(func))
        });
        let text = self.names.text(name);
        Ok(V::Sym(if clash { self.global(&format!("{text}@{p}")) } else { self.global(&text) }))
    }

    pub fn attr(&mut self, v: &V, name: Name) -> Res<V> {
        let text = self.names.text(name);
        let lang = self.r.lang;
        // `String.init`
        if lang == Lang::Swift && matches!(v, V::Lib(_)) && &*text == "init" {
            return Ok(v.clone());
        }
        if let V::Sym(id) = v {
            if let Some(v) = self.run.attrs.get(&(*id, name)) {
                return Ok(v.clone());
            }
            if let P::Global(module) | P::Attr(_, module, _) = self.world.node(*id) {
                if let Some(f) = library::function(lang, &format!("{}.{text}", self.names.text(module))) {
                    return Ok(V::Lib(f));
                }
            }
            let hint = self.world.hint(*id);
            if hint.kinds == 0 {
                let long = library::method(lang, 0, &text).is_some() && lang != Lang::Python;
                self.typed(*id, u16::MAX, if long { kind::LIST } else { kind::OBJ })?;
            } else if !hint.declared && hint.kinds & kind::OBJ == 0 && self.method_of(hint.kinds, name).is_none() {
                self.typed(*id, kind::OBJ, kind::OBJ)?;
            }
        }
        let c = self.look(v)?;
        if lang == Lang::Kotlin {
            if let Some(v) = self.kotlin_field(&c, &text)? {
                return Ok(v);
            }
        }
        match &c {
            // `a?.b.c` is nothing as soon as `a` is.
            V::Null if lang == Lang::Swift => return Ok(V::Null),
            V::Undef | V::Null => return self.fail(Fail::Null),
            V::Sym(id) => {
                let epoch = self.epoch(*id);
                return Ok(V::Sym(self.path(P::Attr(*id, name, epoch))));
            }
            V::Lib(F::TDict) if &*text == "fromkeys" => return Ok(V::Lib(F::FromKeys)),
            V::Lib(F::Chain) if &*text == "from_iterable" => return Ok(V::Lib(F::ChainOf)),
            V::Lib(f) => {
                if let Some(m) = library::kind_of(*f).and_then(|k| self.method_of(k, name)) {
                    return Ok(V::Lib(m));
                }
                let path = self.global(&format!("{f:?}"));
                return Ok(V::Sym(self.path(P::Attr(path, name, 0))));
            }
            V::Ref(id) => match self.obj(*id) {
                Obj::Object(class, fields) => {
                    if let Some((_, v)) = fields.iter().find(|(n, _)| *n == name) {
                        return Ok(v.clone());
                    }
                    // `{...rest, x}`: what is not written comes from `rest`.
                    let spread: Vec<V> = fields.iter().filter(|(n, _)| self.names.text(*n).starts_with("...")).map(|f| f.1.clone()).collect();
                    if let Some(from) = spread.last() {
                        return self.attr(from, name);
                    }
                    match class.clone() {
                        // A promoted field, or one left at its zero.
                        Some(V::Sym(class)) => return Ok(V::Sym(self.path(P::Attr(class, name, 0)))),
                        _ if matches!(lang, Lang::JavaScript | Lang::TypeScript) => return Ok(V::Undef),
                        _ if self.typed_lang() => return self.opaque(&c, name, Args::default(), 0),
                        _ => return self.fail(Fail::Null),
                    }
                }
                Obj::Tuple(items) => {
                    let place = match &*text {
                        "key" | "offset" | "inserted" if lang == Lang::Swift && items.len() == 2 => Some(0),
                        "value" | "element" | "memberAfterInsert" if lang == Lang::Swift && items.len() == 2 => Some(1),
                        _ => text.parse::<usize>().ok(),
                    };
                    if let Some(v) = place.and_then(|i| items.get(i)) {
                        return Ok(v.clone());
                    }
                }
                Obj::Frac(n, d) => match &*text {
                    "numerator" => return Ok(V::Int(*n)),
                    "denominator" => return Ok(V::Int(*d)),
                    _ => {}
                },
                Obj::Slice(a, b, s) => match &*text {
                    "start" => return Ok(a.clone()),
                    "stop" => return Ok(b.clone()),
                    "step" => return Ok(s.clone()),
                    _ => {}
                },
                Obj::Exc(ty, args) => {
                    if &*text == "args" {
                        let args = args.clone();
                        return self.alloc(Obj::Tuple(args));
                    }
                    if &*text == "message" {
                        return Ok(args.first().cloned().unwrap_or(V::Null));
                    }
                    let ty = self.names.id(&ty.clone());
                    let path = self.path(P::Exc(ty));
                    return Ok(V::Sym(self.path(P::Attr(path, name, 0))));
                }
                _ => {}
            },
            _ => {}
        }
        if lang == Lang::Swift && &*text == "indices" && self.kind(&c) == kind::LIST {
            let n = self.drain(&c)?.len() as i128;
            return self.alloc(Obj::Range(0, n, 1));
        }
        if let Some(f) = self.method_of(self.kind(&c), name) {
            // `list.Count` of C# is the length; `list.Count(...)` goes the way of calls.
            let f = if lang == Lang::CSharp && f == F::Count { F::Len } else { f };
            // Read without a call: a property, or a method kept for later.
            let property = matches!(f, F::Len | F::IsEmpty) && lang != Lang::Python
                || matches!(f, F::Keys | F::Values) && lang == Lang::CSharp
                || lang == Lang::Swift && swift::property(f)
                || lang == Lang::Ruby;
            if property {
                return self.lib(f, Args::of(vec![c]), 0);
            }
            return self.alloc(Obj::Bound(v.clone(), name));
        }
        if self.kind(&c) & (kind::NUM | kind::STR | kind::BYTES) != 0 || matches!(c, V::Ref(_)) {
            if matches!(lang, Lang::JavaScript | Lang::TypeScript) {
                return Ok(V::Undef);
            }
            if text.starts_with("__") {
                let path = self.global(&format!("kind{}", self.kind(&c)));
                return Ok(V::Sym(self.path(P::Attr(path, name, 0))));
            }
        }
        if self.typed_lang() {
            return self.opaque(&c, name, Args::default(), 0);
        }
        self.fail(Fail::Null)
    }

    /// A compiler checked that members exist: one we do not know is ours to miss.
    pub(super) fn typed_lang(&self) -> bool {
        matches!(self.r.lang, Lang::Go | Lang::Rust | Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::TypeScript)
    }

    /// A member nobody described, on a value we know. It may change a container.
    pub(super) fn opaque(&mut self, v: &V, name: Name, mut args: Args, site: NodeId) -> Res<V> {
        let callee = self.global("value");
        let callee = self.path(P::Attr(callee, name, 0));
        args.pos.insert(0, v.clone());
        let changes = matches!(v, V::Ref(id) if !matches!(self.obj(*id), Obj::Tuple(_)));
        self.ask(callee, args, changes, site)
    }

    pub fn method_of(&mut self, kinds: u16, name: Name) -> Option<F> {
        let lang = self.r.lang;
        if let Some(f) = self.methods.get(&(lang, kinds, name)) {
            return *f;
        }
        let f = library::method(lang, kinds, &self.names.text(name));
        self.methods.insert((lang, kinds, name), f);
        f
    }

    pub(super) fn set_attr(&mut self, v: &V, name: Name, x: V) -> Res<()> {
        if let V::Sym(id) = v {
            self.typed(*id, kind::OBJ, kind::OBJ)?;
        }
        match self.look(v)? {
            V::Sym(id) => {
                self.run.attrs.insert((id, name), x.clone());
                let path = self.path(P::Attr(id, name, 0));
                self.wrote(path, &x)
            }
            V::Ref(id) => {
                if let Obj::Object(_, fields) = self.touch(id) {
                    match fields.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, v)) => *v = x,
                        None => fields.push((name, x)),
                    }
                    return Ok(());
                }
                self.fail(Fail::Type)
            }
            _ => self.fail(Fail::Null),
        }
    }

    /// Position `i` in `n` items.
    pub fn position(&self, i: i128, n: usize) -> Option<usize> {
        let i = if i < 0 && self.r.negative_index { i + n as i128 } else { i };
        (0..n as i128).contains(&i).then_some(i as usize)
    }

    pub(super) fn missing(&self, rule: Miss, kind: Fail) -> Res<V> {
        match rule {
            Miss::Raise => self.fail(kind),
            Miss::Undefined => Ok(V::Undef),
            Miss::Null => Ok(V::Null),
            Miss::Zero => Ok(V::Int(0)),
        }
    }

    pub fn index(&mut self, v: &V, key: &V) -> Res<V> {
        self.tick(1)?;
        if let V::Sym(id) = v {
            let hint = self.world.hint(*id);
            if hint.kinds == 0 {
                self.meet(&V::Int(0), key)?;
                let numbered = matches!(self.look(key)?, V::Int(_));
                self.typed(*id, u16::MAX, if numbered { kind::LIST } else { kind::OBJ })?;
            }
            self.typed(*id, kind::STR | kind::BYTES | kind::SEQ | kind::OBJ, kind::LIST)?;
        }
        let c = self.look(v)?;
        match &c {
            V::Str(s) => {
                let k = self.need(key, kind::INT, kind::INT)?;
                let V::Int(i) = k else { return self.fail(Fail::Type) };
                if let V::Sym(id) = key {
                    let n = self.world.roll(*id, 41) as usize % s.len().max(1);
                    self.world.want(*id, &V::Int(n as i128));
                }
                if self.r.char_is_int {
                    let b = s.as_bytes();
                    // C reads the final zero.
                    if i == b.len() as i128 && self.r.lang == Lang::C {
                        return Ok(V::Int(0));
                    }
                    return match self.position(i, b.len()) {
                        Some(i) => Ok(V::Int(b[i] as i128)),
                        None => self.fail(Fail::Index),
                    };
                }
                let ch = if s.is_ascii() {
                    self.position(i, s.len()).map(|i| s[i..=i].to_owned())
                } else {
                    let all = self.letters(s);
                    let at = self.position(i, all.len());
                    at.map(|i| self.spelled(&all[i..=i])).transpose()?
                };
                match ch {
                    Some(c) => Ok(V::Str(c.into())),
                    None => self.missing(self.r.miss_index, Fail::Index),
                }
            }
            V::Bytes(b) => match self.need(key, kind::INT, kind::INT)? {
                V::Int(i) => match self.position(i, b.len()) {
                    Some(i) => Ok(V::Int(b[i] as i128)),
                    None => self.fail(Fail::Index),
                },
                _ => self.fail(Fail::Type),
            },
            V::Sym(id) => {
                let mut text = String::new();
                self.canon(key, &mut text, 0)?;
                let hash = hash_str(&text);
                if let Some(v) = self.run.items.get(&(*id, hash)) {
                    return Ok(v.clone());
                }
                self.world.text(hash, &text);
                let epoch = self.epoch(*id);
                Ok(V::Sym(self.path(P::Item(*id, hash, epoch))))
            }
            V::Ref(id) => match self.obj(*id).clone() {
                Obj::List(_) if self.r.lang == Lang::Php && matches!(self.look(key)?, V::Str(_)) => self.missing(self.r.miss_key, Fail::Key),
                Obj::List(items) | Obj::Tuple(items) => {
                    let V::Int(i) = self.need(key, kind::INT, kind::INT)? else {
                        return self.fail(Fail::Type);
                    };
                    if let V::Sym(k) = key {
                        self.world.want(*k, &V::Int(items.len() as i128 - 1));
                    }
                    match self.position(i, items.len()) {
                        Some(i) => Ok(items[i].clone()),
                        None => self.missing(self.r.miss_index, Fail::Index),
                    }
                }
                Obj::Map(items, default) => {
                    if let V::Sym(path) = v {
                        let key = self.look(key)?;
                        self.world.miss(*path, true, &key, &self.names);
                    }
                    for (k, v) in &items {
                        if self.eq(k, key)? {
                            return Ok(v.clone());
                        }
                    }
                    if let Some(make) = default {
                        if self.r.lang == Lang::Ruby {
                            let block = matches!(&make, V::Ref(m) if matches!(self.obj(*m), Obj::Closure(_)));
                            let args = if block { vec![c.clone(), key.clone()] } else { vec![] };
                            return self.call(&make, Args::of(args));
                        }
                        let new = self.call(&make, Args::default())?;
                        if self.r.lang != Lang::Go {
                            self.put(*id, key.clone(), new.clone())?;
                        }
                        return Ok(new);
                    }
                    self.missing(self.r.miss_key, Fail::Key)
                }
                Obj::Range(a, b, s) => {
                    let n = range_len(a, b, s);
                    match self.need(key, kind::INT, kind::INT)? {
                        V::Int(i) => match self.position(i, n) {
                            Some(i) => Ok(V::Int(a + s * i as i128)),
                            None => self.fail(Fail::Index),
                        },
                        _ => self.fail(Fail::Type),
                    }
                }
                Obj::Object(_, fields) => match self.look(key)? {
                    V::Str(s) => match fields.iter().find(|(n, _)| *self.names.text(*n) == *s) {
                        Some((_, v)) => Ok(v.clone()),
                        None => self.missing(self.r.miss_key, Fail::Key),
                    },
                    k if self.key_is_text() => {
                        let s = self.text(&k)?;
                        self.index(v, &V::Str(s.into()))
                    }
                    _ => self.missing(self.r.miss_key, Fail::Key),
                },
                Obj::Match(..) => self.lib(F::MGroup, Args::of(vec![c.clone(), key.clone()]), 0),
                _ => self.fail(Fail::Type),
            },
            V::Lib(_) => Ok(c), // `list[int]`
            _ => self.fail(if c.is_null() { Fail::Null } else { Fail::Type }),
        }
    }

    /// Insert or replace in a map.
    pub fn put(&mut self, id: Id, key: V, value: V) -> Res<()> {
        self.memory(64)?;
        let Obj::Map(items, _) = self.obj(id).clone() else { return self.fail(Fail::Type) };
        let mut at = None;
        for (i, (k, _)) in items.iter().enumerate() {
            if self.eq(k, &key)? {
                at = Some(i);
                break;
            }
        }
        if let Obj::Map(items, _) = self.touch(id) {
            match at {
                Some(i) => items[i].1 = value,
                None => items.push((key, value)),
            }
        }
        Ok(())
    }

    pub(crate) fn set_index(&mut self, v: &V, key: &V, x: V) -> Res<()> {
        self.tick(1)?;
        if let V::Sym(id) = v {
            if self.world.hint(*id).kinds == 0 {
                let numbered = matches!(self.look(key)?, V::Int(_));
                self.typed(*id, u16::MAX, if numbered { kind::LIST } else { kind::MAP })?;
            }
            self.typed(*id, kind::SEQ | kind::OBJ, kind::MAP)?;
        }
        let c = self.look(v)?;
        match &c {
            V::Sym(id) => {
                let mut text = String::new();
                self.canon(key, &mut text, 0)?;
                let hash = hash_str(&text);
                self.world.text(hash, &text);
                self.run.items.insert((*id, hash), x.clone());
                let path = self.path(P::Item(*id, hash, 0));
                self.wrote(path, &x)
            }
            V::Ref(id) => match self.obj(*id).clone() {
                Obj::Map(..) => self.put(*id, key.clone(), x),
                Obj::List(items) if self.r.lang == Lang::Php && !matches!(self.look(key)?, V::Int(i) if i >= 0 && i <= items.len() as i128) => {
                    let pairs = items.into_iter().enumerate().map(|(i, v)| (V::Int(i as i128), v)).collect();
                    *self.touch(*id) = Obj::Map(pairs, None);
                    self.put(*id, key.clone(), x)
                }
                Obj::List(items) => {
                    let k = self.need(key, kind::INT, kind::INT)?;
                    if let V::Ref(s) = &k {
                        if let Obj::Slice(a, b, _) = self.obj(*s).clone() {
                            let (lo, hi) = self.bounds(&a, &b, items.len())?;
                            let new = self.drain(&x)?;
                            if let Obj::List(items) = self.touch(*id) {
                                items.splice(lo..hi.max(lo), new);
                            }
                            return Ok(());
                        }
                    }
                    let V::Int(i) = k else { return self.fail(Fail::Type) };
                    let grows = matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript | Lang::Ruby | Lang::Php);
                    match self.position(i, items.len()) {
                        Some(i) => {
                            if let Obj::List(items) = self.touch(*id) {
                                items[i] = x;
                            }
                            Ok(())
                        }
                        None if grows && i == items.len() as i128 => {
                            if let Obj::List(items) = self.touch(*id) {
                                items.push(x);
                            }
                            Ok(())
                        }
                        None => self.fail(Fail::Index),
                    }
                }
                Obj::Object(..) => match self.look(key)? {
                    V::Str(s) => {
                        let name = self.names.id(&s);
                        self.set_attr(&c, name, x)
                    }
                    k if self.key_is_text() => {
                        let s = self.text(&k)?;
                        let name = self.names.id(&s);
                        self.set_attr(&c, name, x)
                    }
                    _ => self.fail(Fail::Type),
                },
                _ => self.fail(Fail::Type),
            },
            _ => self.fail(if c.is_null() { Fail::Null } else { Fail::Type }),
        }
    }

    pub fn bounds(&mut self, lo: &V, hi: &V, n: usize) -> Res<(usize, usize)> {
        let mut at = |v: &V, default: usize| -> Res<usize> {
            if matches!(v, V::Null | V::Undef) {
                return Ok(default);
            }
            match self.need(v, kind::INT, kind::INT)? {
                V::Int(i) if i < 0 && (self.r.negative_index || self.r.overflow == Overflow::Double) => {
                    Ok((i + n as i128).max(0) as usize)
                }
                V::Int(i) if i < 0 || i > n as i128 && matches!(self.r.lang, Lang::Go | Lang::Rust) => {
                    self.fail(Fail::Index)
                }
                V::Int(i) => Ok(i.min(n as i128) as usize),
                V::Null | V::Undef => Ok(default),
                _ => self.fail(Fail::Type),
            }
        };
        Ok((at(lo, 0)?, at(hi, n)?))
    }

    pub fn slice(&mut self, v: &V, lo: &V, hi: &V, step: &V) -> Res<V> {
        let c = self.need(v, kind::STR | kind::BYTES | kind::SEQ | kind::OBJ, kind::LIST)?;
        if let V::Sym(id) = &c {
            let slice = self.alloc(Obj::Slice(lo.clone(), hi.clone(), step.clone()))?;
            return self.index(&V::Sym(*id), &slice);
        }
        if c.is_null() {
            return self.fail(Fail::Null);
        }
        let step = match self.look(step)? {
            V::Int(0) => return self.fail(Fail::Value),
            V::Int(i) => i,
            V::Null | V::Undef => 1,
            _ => return self.fail(Fail::Type),
        };
        if let V::Str(s) = &c {
            let bytes = self.r.unit == rules::Unit::Byte;
            if s.is_ascii() && step == 1 || bytes && step == 1 {
                let (lo, hi) = self.bounds(lo, hi, s.len())?;
                return match s.get(lo..hi.max(lo)) {
                    Some(part) => Ok(V::str(part)),
                    None => self.fail(Fail::Index),
                };
            }
            let all = self.letters(s);
            let picked = self.cut(&all, lo, hi, step)?;
            let picked = self.spelled(&picked)?;
            return self.string(picked);
        }
        if let V::Bytes(b) = &c {
            let b = b.to_vec();
            return Ok(V::Bytes(self.cut(&b, lo, hi, step)?.into()));
        }
        if let V::Ref(id) = &c {
            match self.obj(*id).clone() {
                Obj::List(v) => {
                    let v = self.cut(&v, lo, hi, step)?;
                    return self.list(v);
                }
                Obj::Tuple(v) => {
                    let v = self.cut(&v, lo, hi, step)?;
                    return self.alloc(Obj::Tuple(v));
                }
                Obj::Range(a, b, s) => {
                    let all: Vec<V> = (0..range_len(a, b, s).min(ITEMS)).map(|i| V::Int(a + s * i as i128)).collect();
                    let v = self.cut(&all, lo, hi, step)?;
                    return self.list(v);
                }
                _ => {}
            }
        }
        self.fail(Fail::Type)
    }

    /// What the language counts in a text: its characters, or units of UTF-16.
    pub fn letters(&self, s: &str) -> Vec<u32> {
        if self.r.unit == rules::Unit::Utf16 {
            s.encode_utf16().map(u32::from).collect()
        } else {
            s.chars().map(u32::from).collect()
        }
    }

    /// The text of some of them. Half of a character is no text here: better not to
    /// run than to show another value than the real one.
    pub fn spelled(&self, letters: &[u32]) -> Res<String> {
        let whole: Option<String> = if self.r.unit == rules::Unit::Utf16 {
            let units: Vec<u16> = letters.iter().map(|u| *u as u16).collect();
            String::from_utf16(&units).ok()
        } else {
            letters.iter().map(|c| char::from_u32(*c)).collect()
        };
        whole.ok_or_else(|| Stop::Unsupported("half of a character".into()))
    }

    /// For what is read by characters here and by units there.
    pub fn no_pair(&self, s: &str) -> Res<()> {
        let pair = self.r.unit == rules::Unit::Utf16 && s.chars().any(|c| c > '\u{ffff}');
        if pair { Err(Stop::Unsupported("a character of two units".into())) } else { Ok(()) }
    }

    pub(super) fn cut<T: Clone>(&mut self, all: &[T], lo: &V, hi: &V, step: i128) -> Res<Vec<T>> {
        self.tick(all.len() as u64 / 4)?;
        if step > 0 {
            let (lo, hi) = self.bounds(lo, hi, all.len())?;
            return Ok(all.get(lo..hi.max(lo)).unwrap_or(&[]).iter().step_by(step as usize).cloned().collect());
        }
        // Backwards: missing bounds are the two ends.
        let n = all.len() as i128;
        let mut at = |v: &V, default: i128| -> Res<i128> {
            match self.look(v)? {
                V::Int(i) if i < 0 => Ok((i + n).max(-1)),
                V::Int(i) => Ok(i.min(n - 1)),
                _ => Ok(default),
            }
        };
        let (mut i, end) = (at(lo, n - 1)?, at(hi, -1)?);
        let mut out = Vec::new();
        while i > end && i >= 0 {
            out.push(all[i as usize].clone());
            i += step;
        }
        Ok(out)
    }
}
