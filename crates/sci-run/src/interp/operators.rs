//! Operators, under the rules of the language.
use super::*;

impl<'t> M<'t> {
    pub fn truthy(&mut self, v: &V) -> Res<bool> {
        if let V::Sym(id) = v {
            let hint = self.world.hint(*id);
            if !hint.declared && hint.kinds & !kind::OBJ == 0 && !hint.truth {
                self.learn(*id, |h| h.truth = true)?;
            }
        }
        let v = self.look(v)?;
        let t = self.r.truth;
        Ok(match &v {
            V::Undef | V::Null => false,
            V::Bool(b) => *b,
            V::Int(i) => *i != 0 || t == Truth::NilFalse,
            V::Float(f) => *f != 0.0 && !f.is_nan() || t == Truth::NilFalse || f.is_nan() && t == Truth::Empty,
            V::Str(s) => match t {
                Truth::Empty | Truth::Scalars => !s.is_empty(),
                Truth::Php => !s.is_empty() && &**s != "0",
                Truth::NilFalse | Truth::Zero => true,
            },
            V::Bytes(b) => !b.is_empty() || matches!(t, Truth::NilFalse | Truth::Zero),
            V::Sym(_) | V::Lib(_) => true,
            V::Ref(id) => {
                let empty = match self.obj(*id) {
                    Obj::List(v) | Obj::Tuple(v) | Obj::Set(v) => v.is_empty(),
                    Obj::Map(v, _) => v.is_empty(),
                    Obj::Range(a, b, c) => if *c > 0 { a >= b } else { a <= b },
                    Obj::Frac(n, _) => *n == 0,
                    _ => false,
                };
                !(empty && matches!(t, Truth::Empty | Truth::Php))
            }
        })
    }

    /// Two unknowns meet: they are numbers, or what the other one is.
    pub(super) fn meet(&mut self, a: &V, b: &V) -> Res<()> {
        for (x, y) in [(a, b), (b, a)] {
            let Some(id) = self.unknown(x) else { continue };
            if self.world.hint(id).null && y.is_null() {
                continue;
            }
            let k = match y {
                V::Sym(other) => match self.world.hint(*other).kinds {
                    0 => kind::INT,
                    k => k.isolate_lowest_one(),
                },
                y => self.kind(y),
            };
            if k != 0 && k < library::REGEX {
                self.learn(id, |h| h.kinds |= k)?;
            }
        }
        Ok(())
    }

    pub(super) fn want(&mut self, a: &V, b: &V) {
        for (x, y) in [(a, b), (b, a)] {
            if let V::Sym(id) = x {
                self.world.want(*id, y);
            }
        }
    }

    pub(super) fn null_test(&mut self, v: &V) -> Res<bool> {
        if let V::Sym(id) = v {
            if !self.world.hint(*id).null {
                self.learn(*id, |h| h.null = true)?;
            }
        }
        Ok(self.look(v)?.is_null())
    }

    pub fn eq(&mut self, a: &V, b: &V) -> Res<bool> {
        self.nested(|m| m.eq_in(a, b))
    }

    pub(super) fn eq_in(&mut self, a: &V, b: &V) -> Res<bool> {
        self.tick(1)?;
        if a.is_null() || b.is_null() {
            return self.null_test(if a.is_null() { b } else { a });
        }
        if let (V::Sym(x), V::Sym(y)) = (a, b) {
            if x == y {
                return Ok(true);
            }
        }
        self.meet(a, b)?;
        let (x, y) = (self.look(a)?, self.look(b)?);
        // `kind == "TABLE"` says that `kind` may be a string.
        for (from, sym, other) in [(a, &x, &y), (b, &y, &x)] {
            if let (V::Sym(id), V::Sym(_), V::Str(_) | V::Int(_) | V::Bool(_)) = (from, sym, other) {
                let (h, k) = (self.world.hint(*id), self.kind(other));
                if !h.declared && h.kinds & k == 0 {
                    self.learn(*id, |h| h.kinds |= k)?;
                }
            }
        }
        self.want(a, &y);
        self.want(b, &x);
        self.same_value(&x, &y, 0)
    }

    pub(super) fn same_value(&mut self, x: &V, y: &V, depth: u32) -> Res<bool> {
        self.tick(1)?;
        if depth > 30 {
            return Err(Stop::Limit("depth of a value"));
        }
        let loose = self.r.loose_eq;
        Ok(match (x, y) {
            (V::Undef | V::Null, V::Undef | V::Null) => true,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::Str(a), V::Str(b)) => a == b,
            (V::Bytes(a), V::Bytes(b)) => a == b,
            (V::Lib(a), V::Lib(b)) => a == b,
            (V::Str(s), n @ (V::Int(_) | V::Float(_))) | (n @ (V::Int(_) | V::Float(_)), V::Str(s)) => {
                loose && s.trim().parse::<f64>().ok().is_some_and(|f| Some(f) == self.number(n))
            }
            (V::Sym(a), V::Sym(b)) if a == b => true,
            (V::Sym(a), V::Sym(b)) => {
                let (a, b) = if self.world.hash(*a) < self.world.hash(*b) { (*a, *b) } else { (*b, *a) };
                let other = self.world.hash(b);
                self.oracle(a, other, 30)
            }
            (V::Ref(a), V::Ref(b)) if a == b => true,
            (V::Ref(a), V::Ref(b)) => {
                if self.r.identity_eq {
                    return Ok(false);
                }
                match (self.obj(*a).clone(), self.obj(*b).clone()) {
                    (Obj::List(p), Obj::List(q)) | (Obj::Tuple(p), Obj::Tuple(q)) => {
                        if p.len() != q.len() {
                            return Ok(false);
                        }
                        for (p, q) in p.iter().zip(&q) {
                            if !self.eq(p, q)? {
                                return Ok(false);
                            }
                        }
                        true
                    }
                    (Obj::Set(p), Obj::Set(q)) => {
                        if p.len() != q.len() {
                            return Ok(false);
                        }
                        for v in &p {
                            if !self.has(&q, v)? {
                                return Ok(false);
                            }
                        }
                        true
                    }
                    (Obj::Map(p, _), Obj::Map(q, _)) => {
                        if p.len() != q.len() {
                            return Ok(false);
                        }
                        for (k, v) in &p {
                            let mut found = false;
                            for (l, w) in &q {
                                if self.eq(k, l)? {
                                    found = self.eq(v, w)?;
                                    break;
                                }
                            }
                            if !found {
                                return Ok(false);
                            }
                        }
                        true
                    }
                    (Obj::Object(..), Obj::Object(..)) | (Obj::Frac(..), Obj::Frac(..)) | (Obj::Range(..), Obj::Range(..)) => {
                        let (mut s, mut t) = (String::new(), String::new());
                        self.canon(x, &mut s, depth + 1)?;
                        self.canon(y, &mut t, depth + 1)?;
                        s == t
                    }
                    _ => false,
                }
            }
            _ => match (self.number(x), self.number(y)) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            },
        })
    }

    pub fn number(&self, v: &V) -> Option<f64> {
        Some(match v {
            V::Int(i) => *i as f64,
            V::Float(f) => *f,
            V::Bool(b) => *b as u8 as f64,
            V::Ref(id) => match self.obj(*id) {
                Obj::Frac(n, d) => *n as f64 / *d as f64,
                _ => return None,
            },
            _ => return None,
        })
    }

    /// Order of two values, `None` when they have none (NaN).
    pub fn order(&mut self, a: &V, b: &V) -> Res<Option<Ordering>> {
        self.nested(|m| m.order_in(a, b))
    }

    pub(super) fn order_in(&mut self, a: &V, b: &V) -> Res<Option<Ordering>> {
        self.tick(1)?;
        self.meet(a, b)?;
        let (x, y) = (self.look(a)?, self.look(b)?);
        for (from, sym, other) in [(a, &x, &y), (b, &y, &x)] {
            if let (V::Sym(id), V::Sym(_)) = (from, sym) {
                let k = if matches!(other, V::Str(_)) { kind::STR } else { kind::INT };
                if !self.world.hint(*id).declared && self.world.hint(*id).kinds & k == 0 {
                    self.learn(*id, |h| h.kinds |= k)?;
                }
            }
        }
        self.want(a, &y);
        self.want(b, &x);
        Ok(match (&x, &y) {
            (V::Str(a), V::Str(b)) => Some(a.cmp(b)),
            (V::Bytes(a), V::Bytes(b)) => Some(a.cmp(b)),
            (V::Int(a), V::Int(b)) => Some(a.cmp(b)),
            (V::Ref(p), V::Ref(q)) if self.number(&x).is_none() => {
                let pair = match (self.obj(*p), self.obj(*q)) {
                    (Obj::List(p), Obj::List(q)) | (Obj::Tuple(p), Obj::Tuple(q)) => (p.clone(), q.clone()),
                    _ => return self.fail(Fail::Type),
                };
                for (p, q) in pair.0.iter().zip(&pair.1) {
                    if !self.eq(p, q)? {
                        return self.order(p, q);
                    }
                }
                Some(pair.0.len().cmp(&pair.1.len()))
            }
            (V::Sym(p), V::Sym(q)) => {
                // Objects with an order of their own.
                let (p, q) = (self.world.roll(*p, 31), self.world.roll(*q, 31));
                Some(p.cmp(&q))
            }
            (V::Sym(p), other) | (other, V::Sym(p)) if !other.is_null() => {
                // Something with an order of its own, met with a plain value.
                let mut text = String::new();
                self.canon(other, &mut text, 0)?;
                let less = self.oracle(*p, hash_str(&text), 50) == matches!(x, V::Sym(_));
                Some(if less { Ordering::Less } else { Ordering::Greater })
            }
            _ => match (self.number(&x), self.number(&y)) {
                (Some(a), Some(b)) => a.partial_cmp(&b),
                _ if self.r.lang == Lang::JavaScript || self.r.lang == Lang::TypeScript => None,
                _ => return self.fail(Fail::Type),
            },
        })
    }

    /// An integer result, under the overflow rule of the language.
    pub fn int(&self, v: Option<i128>) -> Res<V> {
        let Some(v) = v else {
            return Err(Stop::Unsupported("integer beyond 128 bits".into()));
        };
        let wrap = |bits: u32| {
            let m = 1i128 << bits;
            let r = v.rem_euclid(m);
            if r >= m / 2 { r - m } else { r }
        };
        Ok(match self.r.overflow {
            Overflow::Big => V::Int(v),
            Overflow::Double if v.abs() < 1 << 53 => V::Int(v),
            Overflow::Double => V::Float(v as f64),
            Overflow::Wrap(bits) => V::Int(wrap(bits)),
            Overflow::Panic(bits) if wrap(bits) == v => V::Int(v),
            Overflow::Panic(_) => return self.fail(Fail::Value),
        })
    }

    pub fn float(&self, f: f64) -> V {
        if self.r.overflow == Overflow::Double && f == f.trunc() && f.abs() < 9e15 {
            return V::Int(f as i128);
        }
        V::Float(f)
    }

    pub(super) fn frac(&mut self, n: i128, d: i128) -> Res<V> {
        if d == 0 {
            return self.fail(Fail::Zero);
        }
        let g = gcd(n, d).max(1) * d.signum();
        self.alloc(Obj::Frac(n / g, d / g))
    }

    pub fn fraction(&mut self, n: &V, d: &V) -> Res<V> {
        let get = |m: &Self, v: &V| match v {
            V::Int(i) => Some((*i, 1)),
            V::Bool(b) => Some((*b as i128, 1)),
            V::Ref(id) => match m.obj(*id) {
                Obj::Frac(n, d) => Some((*n, *d)),
                _ => None,
            },
            _ => None,
        };
        let (n, d) = (self.need(n, kind::NUM, kind::INT)?, self.need(d, kind::NUM, kind::INT)?);
        match (get(self, &n), get(self, &d)) {
            (Some((a, b)), Some((c, e))) => match (a.checked_mul(e), b.checked_mul(c)) {
                (Some(n), Some(d)) => self.frac(n, d),
                _ => Err(Stop::Limit("size of a number")),
            },
            _ => self.fail(Fail::Type),
        }
    }

    pub fn binary(&mut self, op: Op, a: &V, b: &V) -> Res<V> {
        self.tick(1)?;
        Ok(match op {
            Op::Eq => V::Bool(self.eq(a, b)?),
            Op::Ne => V::Bool(!self.eq(a, b)?),
            Op::Is => V::Bool(self.is(a, b)?),
            Op::IsNot => V::Bool(!self.is(a, b)?),
            Op::Lt => V::Bool(self.order(a, b)? == Some(Ordering::Less)),
            Op::Le => V::Bool(matches!(self.order(a, b)?, Some(Ordering::Less | Ordering::Equal))),
            Op::Gt => V::Bool(self.order(a, b)? == Some(Ordering::Greater)),
            Op::Ge => V::Bool(matches!(self.order(a, b)?, Some(Ordering::Greater | Ordering::Equal))),
            Op::Cmp => match self.order(a, b)? {
                Some(o) => V::Int(o as i128),
                None => V::Null,
            },
            Op::In => V::Bool(self.contains(b, a)?),
            Op::NotIn => V::Bool(!self.contains(b, a)?),
            Op::InstanceOf => V::Bool(self.instance(a, b)?),
            Op::Xor => V::Bool(self.truthy(a)? != self.truthy(b)?),
            Op::Comma => b.clone(),
            _ => self.arith(op, a, b)?,
        })
    }

    pub fn is(&mut self, a: &V, b: &V) -> Res<bool> {
        if a.is_null() || b.is_null() {
            return self.null_test(if a.is_null() { b } else { a });
        }
        if let (V::Sym(x), V::Sym(y)) = (a, b) {
            if x == y {
                return Ok(true);
            }
        }
        let (x, y) = (self.look(a)?, self.look(b)?);
        Ok(match (&x, &y) {
            (V::Ref(a), V::Ref(b)) => a == b,
            (V::Sym(a), V::Sym(b)) => a == b,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::Bool(_), _) | (_, V::Bool(_)) => {
                self.meet(a, b)?;
                false
            }
            _ => self.eq(a, b)?,
        })
    }

    pub fn contains(&mut self, container: &V, x: &V) -> Res<bool> {
        let c = self.need(container, kind::STR | kind::BYTES | kind::SEQ | kind::OBJ, kind::LIST)?;
        match &c {
            V::Str(s) => {
                let x0 = self.need(x, kind::STR, kind::STR)?;
                if let V::Sym(id) = container {
                    self.world.want(*id, &x0);
                }
                match &x0 {
                    V::Str(t) => Ok(s.contains(&**t)),
                    V::Int(i) => Ok(char::from_u32(*i as u32).is_some_and(|c| s.contains(c))),
                    _ => self.fail(Fail::Type),
                }
            }
            V::Bytes(b) => match self.look(x)? {
                V::Bytes(t) => Ok(t.is_empty() || b.windows(t.len()).any(|w| *w == *t)),
                V::Int(i) => Ok(b.iter().any(|c| *c as i128 == i)),
                _ => self.fail(Fail::Type),
            },
            V::Sym(id) => {
                let mut text = String::new();
                self.canon(x, &mut text, 0)?;
                Ok(self.exists(*id, hash_str(&text)))
            }
            V::Ref(id) => {
                if let (V::Sym(path), V::Str(_) | V::Int(_)) = (container, self.look(x)?) {
                    // Remember what was looked for, even in an empty container.
                    let is_map = matches!(self.obj(*id), Obj::Map(..));
                    let x = self.look(x)?;
                    self.world.miss(*path, is_map, &x, &self.names);
                }
                match self.obj(*id).clone() {
                    Obj::List(v) | Obj::Tuple(v) => {
                        self.scanned(v.len());
                        self.has(&v, x)
                    }
                    Obj::Set(v) => self.has(&v, x),
                    Obj::Map(v, _) => {
                        for (k, _) in &v {
                            if self.eq(k, x)? {
                                return Ok(true);
                            }
                        }
                        Ok(false)
                    }
                    Obj::Range(a, b, s) => Ok(match self.look(x)? {
                        V::Int(i) => s != 0 && (i - a) % s == 0 && if s > 0 { i >= a && i < b } else { i <= a && i > b },
                        _ => false,
                    }),
                    Obj::Iter(_) => {
                        while let Some(v) = self.step(&c)? {
                            if self.eq(&v, x)? {
                                return Ok(true);
                            }
                        }
                        Ok(false)
                    }
                    Obj::Object(_, fields) => match self.look(x)? {
                        V::Str(s) => Ok(fields.iter().any(|(n, _)| *self.names.text(*n) == *s)),
                        _ => Ok(false),
                    },
                    _ => self.fail(Fail::Type),
                }
            }
            _ => self.fail(Fail::Type),
        }
    }

    /// Does the unknown object `id` hold the key of hash `key`?
    pub fn exists(&mut self, id: PathId, key: u64) -> bool {
        self.run.items.contains_key(&(id, key)) || self.oracle(id, key, 60)
    }

    pub fn instance(&mut self, v: &V, ty: &V) -> Res<bool> {
        let ty = self.look(ty)?;
        if let V::Ref(id) = &ty {
            if let Obj::Tuple(all) | Obj::List(all) = self.obj(*id).clone() {
                // Every type is asked, so that each one is known to be possible.
                let mut any = false;
                for t in &all {
                    any |= self.instance(v, t)?;
                }
                return Ok(any);
            }
        }
        match &ty {
            V::Lib(f) => {
                let Some(k) = library::kind_of(*f) else { return Ok(false) };
                if let V::Sym(id) = v {
                    let h = self.world.hint(*id);
                    if h.kinds & k == 0 && !(h.declared && h.kinds != kind::OBJ) {
                        let first = k.isolate_lowest_one();
                        self.learn(*id, |h| h.kinds |= first | if h.kinds == 0 { kind::OBJ } else { 0 })?;
                    }
                }
                let v = self.look(v)?;
                Ok(!v.is_null() && self.kind(&v) & k != 0)
            }
            V::Sym(t) => {
                if let V::Sym(id) = v {
                    let h = self.world.hint(*id);
                    if h.kinds & kind::OBJ == 0 && !(h.declared && h.kinds != 0) {
                        self.learn(*id, |h| h.kinds |= kind::OBJ)?;
                    }
                }
                match self.look(v)? {
                    // `T(…)` is a `T`.
                    V::Sym(id) => Ok(match self.world.node(id) {
                        P::Call(callee, ..) if callee == *t => true,
                        P::Exc(n) => {
                            let t = self.type_name(*t);
                            rules::catches(&t, &self.names.text(n))
                        }
                        _ => {
                            let t = self.world.hash(*t);
                            self.oracle(id, t, 55)
                        }
                    }),
                    V::Ref(id) => match self.obj(id).clone() {
                        Obj::Object(Some(class), _) => self.same_value(&class, &ty, 0),
                        Obj::Exc(name, _) => {
                            let t = self.type_name(*t);
                            Ok(rules::catches(&t, &name))
                        }
                        _ => Ok(false),
                    },
                    _ => Ok(false),
                }
            }
            _ => Ok(false),
        }
    }

    pub fn type_name(&self, id: PathId) -> Rc<str> {
        match self.world.node(id) {
            P::Global(n) | P::Attr(_, n, _) => self.names.text(n),
            _ => "Exception".into(),
        }
    }

    /// `id` names an exception class: calling it makes one.
    pub(super) fn throwable(&self, id: PathId) -> Option<Rc<str>> {
        let named = matches!(self.world.node(id), P::Global(_) | P::Attr(..));
        Some(self.type_name(id)).filter(|ty| named && (ty.ends_with("Error") || ty.ends_with("Exception")))
    }

    pub(super) fn arith(&mut self, op: Op, a: &V, b: &V) -> Res<V> {
        if op == Op::Mod {
            if let V::Str(f) = self.look(a)? {
                return self.printf(&f, b);
            }
        }
        if op == Op::Mul && self.unknown(a).is_some() != self.unknown(b).is_some() {
            // `sep * n`: the unknown side is a count.
            for x in [a, b] {
                if let Some(id) = self.unknown(x) {
                    self.learn(id, |h| h.kinds |= kind::INT)?;
                }
            }
        }
        if op == Op::Div {
            for (x, y) in [(a, b), (b, a)] {
                // `path / "name"`
                if let (Some(id), V::Str(_)) = (self.unknown(x), self.look(y)?) {
                    self.typed(id, u16::MAX, kind::OBJ)?;
                }
            }
        }
        self.meet(a, b)?;
        let (x, y) = (self.look(a)?, self.look(b)?);
        for (from, sym, other) in [(a, &x, &y), (b, &y, &x)] {
            if let (V::Sym(id), V::Sym(_), V::Int(_) | V::Float(_) | V::Str(_)) = (from, sym, other) {
                let k = if op == Op::Add { self.kind(other) } else { kind::INT };
                let h = self.world.hint(*id);
                if !h.declared && h.kinds & (k | kind::OBJ) == 0 {
                    self.learn(*id, |h| h.kinds |= k)?;
                }
            }
        }
        if matches!((&x, &y), (V::Sym(_), _) | (_, V::Sym(_))) && !x.is_null() && !y.is_null() {
            // Operators of an unknown class: an unknown call.
            let callee = self.global(op.word());
            return self.ask(callee, Args::of(vec![x, y]), false, 0);
        }
        if op == Op::Concat {
            let s = self.text(&x)? + &self.text(&y)?;
            self.joined(s.len());
            return self.string(s);
        }
        if self.r.char_is_int && matches!(self.r.lang, Lang::C | Lang::Cpp) {
            match (op, &x, &y) {
                (Op::Add, V::Str(s), V::Int(c)) if self.r.lang == Lang::Cpp => {
                    let c = char::from_u32(*c as u32).unwrap_or('?');
                    return self.string(format!("{s}{c}"));
                }
                (Op::Add, V::Str(s), V::Int(i)) => {
                    // A pointer into a text is the rest of it.
                    return match usize::try_from(*i).ok().and_then(|i| s.get(i..)) {
                        Some(rest) => Ok(V::str(rest)),
                        None => self.fail(Fail::Index),
                    };
                }
                (Op::Sub, V::Str(p), V::Str(from)) => return Ok(V::Int(from.len() as i128 - p.len() as i128)),
                (Op::Add, V::Ref(_), V::Int(_)) if self.kind(&x) == kind::LIST => {
                    return self.slice(&x, &y, &V::Null, &V::Null);
                }
                _ => {}
            }
        }
        if op == Op::Add {
            match (&x, &y) {
                (V::Str(p), V::Str(q)) => {
                    self.joined(p.len() + q.len());
                    return self.string(format!("{p}{q}"));
                }
                (V::Bytes(p), V::Bytes(q)) => return Ok(V::Bytes([&**p, &**q].concat().into())),
                (V::Str(_), _) | (_, V::Str(_)) if self.r.concat_any => {
                    let s = self.text(&x)? + &self.text(&y)?;
                    self.joined(s.len());
                    return self.string(s);
                }
                (V::Ref(p), V::Ref(q)) => match (self.obj(*p), self.obj(*q)) {
                    (Obj::List(p), Obj::List(q)) => {
                        let all = [&p[..], &q[..]].concat();
                        return self.list(all);
                    }
                    (Obj::Tuple(p), Obj::Tuple(q)) => {
                        let all = [&p[..], &q[..]].concat();
                        return self.alloc(Obj::Tuple(all));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if op == Op::Mul {
            let pair = match (&x, &y) {
                (V::Int(n), s) | (s, V::Int(n)) if matches!(s, V::Str(_) | V::Ref(_)) => Some((*n, s.clone())),
                _ => None,
            };
            if let Some((n, s)) = pair {
                let n = n.clamp(0, 1 << 20) as usize;
                if let V::Str(s) = &s {
                    self.memory((n * s.len()) as u64)?;
                    return self.string(s.repeat(n));
                }
                if let V::Ref(id) = &s {
                    let (items, tuple) = match self.obj(*id) {
                        Obj::List(v) => (v.clone(), false),
                        Obj::Tuple(v) => (v.clone(), true),
                        _ => (vec![], false),
                    };
                    if self.number(&s).is_none() {
                        self.memory((n * items.len() * 32) as u64)?;
                        let all: Vec<V> = std::iter::repeat_n(items, n).flatten().collect();
                        return self.alloc(if tuple { Obj::Tuple(all) } else { Obj::List(all) });
                    }
                }
            }
        }
        if let (V::Ref(p), V::Ref(q)) = (&x, &y) {
            let f = match op {
                Op::BitOr => Some(F::Union),
                Op::BitAnd => Some(F::Intersection),
                Op::Sub => Some(F::Difference),
                Op::BitXor => Some(F::SymDiff),
                _ => None,
            };
            if let (Obj::Set(_), Obj::Set(_), Some(f)) = (self.obj(*p), self.obj(*q), f) {
                return self.lib(f, Args::of(vec![x, y]), 0);
            }
            if let (Obj::Map(..), Obj::Map(..), Op::BitOr) = (self.obj(*p), self.obj(*q), op) {
                return self.lib(F::Merge, Args::of(vec![x, y]), 0);
            }
        }
        if matches!(op, Op::Match | Op::NotMatch | Op::MatMul | Op::Send) {
            let callee = self.global(op.word());
            return self.ask(callee, Args::of(vec![x, y]), op == Op::Send, 0);
        }
        if op == Op::Shl && self.kind(&x) & kind::LIST != 0 {
            return self.lib(F::Push, Args::of(vec![x, y]), 0);
        }
        if op == Op::Shl && self.kind(&x) == kind::SET && self.r.lang == Lang::Ruby {
            return self.lib(F::Add, Args::of(vec![x, y]), 0);
        }
        self.numeric(op, &x, &y)
    }

    pub(super) fn numeric(&mut self, op: Op, x: &V, y: &V) -> Res<V> {
        let int = |v: &V| match v {
            V::Int(i) => Some(*i),
            V::Bool(b) => Some(*b as i128),
            _ => None,
        };
        let is_frac = |m: &Self, v: &V| matches!(v, V::Ref(id) if matches!(m.obj(*id), Obj::Frac(..)));
        if (is_frac(self, x) || is_frac(self, y)) && !matches!(x, V::Float(_)) && !matches!(y, V::Float(_)) {
            return self.frac_op(op, x, y);
        }
        if let (Some(a), Some(b)) = (int(x), int(y)) {
            if matches!((x, y), (V::Bool(_), V::Bool(_))) {
                match op {
                    Op::BitAnd => return Ok(V::Bool(a & b != 0)),
                    Op::BitOr => return Ok(V::Bool(a | b != 0)),
                    Op::BitXor => return Ok(V::Bool(a != b)),
                    _ => {}
                }
            }
            let divides = matches!(op, Op::Div | Op::IntDiv | Op::Mod);
            if divides && b == 0 {
                if self.r.overflow == Overflow::Double {
                    return Ok(V::Float(if op == Op::Mod || a == 0 { f64::NAN } else { f64::INFINITY * a.signum() as f64 }));
                }
                return self.fail(Fail::Zero);
            }
            let floor = |a: i128, b: i128| a.checked_div_euclid(b).map(|q| {
                let r = a.rem_euclid(b);
                if b < 0 && r != 0 { q - 1 } else { q }
            });
            return match op {
                Op::Add => self.int(a.checked_add(b)),
                Op::Sub => self.int(a.checked_sub(b)),
                Op::Mul => self.int(a.checked_mul(b)),
                Op::Div if self.r.div_float => {
                    let f = a as f64 / b as f64;
                    Ok(if self.r.lang == Lang::Php && a % b == 0 { V::Int(a / b) } else { self.float(f) })
                }
                Op::Div | Op::IntDiv if self.r.floor || op == Op::IntDiv && self.r.lang == Lang::Python => {
                    self.int(floor(a, b))
                }
                Op::Div | Op::IntDiv => self.int(a.checked_div(b)),
                Op::Mod if self.r.floor => {
                    let r = a.rem_euclid(b);
                    self.int(Some(if b < 0 && r != 0 { r + b } else { r }))
                }
                Op::Mod => self.int(a.checked_rem(b)),
                Op::Pow if b < 0 => Ok(V::Float((a as f64).powi(b.max(-1000) as i32))),
                Op::Pow => self.int(u32::try_from(b).ok().and_then(|b| a.checked_pow(b))),
                Op::Shl => self.int(u32::try_from(b).ok().filter(|b| *b < 100).and_then(|b| a.checked_mul(1i128.checked_shl(b)?))),
                Op::Shr | Op::UShr if b < 0 => self.fail(Fail::Value),
                Op::Shr | Op::UShr => Ok(V::Int(a >> b.min(120))),
                Op::BitAnd => Ok(V::Int(a & b)),
                Op::BitOr => Ok(V::Int(a | b)),
                Op::BitXor => Ok(V::Int(a ^ b)),
                Op::AndNot => Ok(V::Int(a & !b)),
                _ => Err(Stop::Unsupported(format!("operator {}", op.word()))),
            };
        }
        let (Some(a), Some(b)) = (self.number(x), self.number(y)) else {
            return self.fail(Fail::Type);
        };
        if b == 0.0 && matches!(op, Op::Div | Op::IntDiv | Op::Mod) && self.r.lang == Lang::Python {
            return self.fail(Fail::Zero);
        }
        Ok(self.float(match op {
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => a / b,
            Op::IntDiv => (a / b).floor(),
            Op::Mod if self.r.floor => a - b * (a / b).floor(),
            Op::Mod => a % b,
            Op::Pow => a.powf(b),
            _ => return self.fail(Fail::Type),
        }))
    }

    pub(super) fn frac_op(&mut self, op: Op, x: &V, y: &V) -> Res<V> {
        let get = |m: &Self, v: &V| match v {
            V::Int(i) => Some((*i, 1)),
            V::Bool(b) => Some((*b as i128, 1)),
            V::Ref(id) => match m.obj(*id) {
                Obj::Frac(n, d) => Some((*n, *d)),
                _ => None,
            },
            _ => None,
        };
        let (Some((a, b)), Some((c, d))) = (get(self, x), get(self, y)) else {
            return self.fail(Fail::Type);
        };
        let big = || Stop::Limit("size of a number");
        let mul = |a: i128, b: i128| a.checked_mul(b).ok_or_else(big);
        match op {
            Op::Add => self.frac((mul(a, d)?).checked_add(mul(c, b)?).ok_or_else(big)?, mul(b, d)?),
            Op::Sub => self.frac((mul(a, d)?).checked_sub(mul(c, b)?).ok_or_else(big)?, mul(b, d)?),
            Op::Mul => self.frac(mul(a, c)?, mul(b, d)?),
            Op::Div => self.frac(mul(a, d)?, mul(b, c)?),
            Op::IntDiv | Op::Mod => {
                let (n, m) = (mul(a, d)?, mul(b, c)?);
                if m == 0 {
                    return self.fail(Fail::Zero);
                }
                let q = if m > 0 { n.div_euclid(m) } else { (-n).div_euclid(-m) };
                if op == Op::IntDiv {
                    return Ok(V::Int(q));
                }
                let part = mul(q, c)?;
                self.frac(mul(a, d)?.checked_sub(mul(part, b)?).ok_or_else(big)?, mul(b, d)?)
            }
            _ => self.fail(Fail::Type),
        }
    }

    /// The value as `str()`, `String()` or an interpolation writes it.
    pub fn text(&mut self, v: &V) -> Res<String> {
        self.tick(1)?;
        let v = self.look(v)?;
        let lang = self.r.lang;
        Ok(match &v {
            V::Str(s) => s.to_string(),
            V::Int(i) => i.to_string(),
            V::Float(f) => text::float(*f, lang),
            V::Bool(b) => match (lang, b) {
                (Lang::Python, true) => "True".into(),
                (Lang::Python, false) => "False".into(),
                (Lang::Php, true) => "1".into(),
                (Lang::Php, false) => String::new(),
                (_, b) => b.to_string(),
            },
            V::Undef => "undefined".into(),
            V::Null => match lang {
                Lang::Python => "None",
                Lang::JavaScript | Lang::TypeScript => "null",
                Lang::Go => "<nil>",
                _ => "",
            }
            .into(),
            V::Ref(id) if matches!(self.obj(*id), Obj::Exc(..)) => {
                let Obj::Exc(_, args) = self.obj(*id).clone() else { return Ok(String::new()) };
                match args.first() {
                    Some(v) => self.text(v)?,
                    None => String::new(),
                }
            }
            _ => self.repr(&v, 0)?,
        })
    }

    pub fn repr(&mut self, v: &V, depth: u32) -> Res<String> {
        self.nested(|m| m.repr_in(v, depth))
    }

    pub(super) fn repr_in(&mut self, v: &V, depth: u32) -> Res<String> {
        self.tick(1)?;
        if depth > 20 {
            return Err(Stop::Limit("depth of a value"));
        }
        let v = self.look(v)?;
        Ok(match &v {
            V::Str(s) if self.r.lang == Lang::Python => {
                let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
                let mut out = String::from(quote);
                for c in s.chars() {
                    match c {
                        '\n' => out.push_str("\\n"),
                        '\t' => out.push_str("\\t"),
                        '\r' => out.push_str("\\r"),
                        '\\' => out.push_str("\\\\"),
                        c if c == quote => {
                            out.push('\\');
                            out.push(c);
                        }
                        c if (c as u32) < 32 || c as u32 == 127 => out.push_str(&format!("\\x{:02x}", c as u32)),
                        c => out.push(c),
                    }
                }
                out.push(quote);
                out
            }
            V::Str(s) => format!("{s:?}"),
            V::Bytes(b) => format!("b'{}'", b.escape_ascii()),
            V::Sym(id) => format!("⟨{:016x}⟩", self.world.hash(*id)),
            V::Ref(id) => {
                let (open, items, close) = match self.obj(*id).clone() {
                    Obj::List(v) => ("[", v, "]"),
                    Obj::Tuple(v) if v.len() == 1 => ("(", v, ",)"),
                    Obj::Tuple(v) => ("(", v, ")"),
                    Obj::Set(v) if v.is_empty() => ("set(", v, ")"),
                    Obj::Set(v) => ("{", v, "}"),
                    Obj::Map(v, _) => {
                        let mut parts = Vec::new();
                        for (k, v) in v {
                            parts.push(format!("{}: {}", self.repr(&k, depth + 1)?, self.repr(&v, depth + 1)?));
                        }
                        return Ok(format!("{{{}}}", parts.join(", ")));
                    }
                    Obj::Range(a, b, 1) => return Ok(format!("range({a}, {b})")),
                    Obj::Frac(n, 1) => return Ok(n.to_string()),
                    Obj::Frac(n, d) => return Ok(format!("{n}/{d}")),
                    _ => {
                        let mut out = String::new();
                        self.canon(&v, &mut out, depth)?;
                        return Ok(format!("⟨{:016x}⟩", hash_str(&out)));
                    }
                };
                let mut parts = Vec::new();
                for v in &items {
                    parts.push(self.repr(v, depth + 1)?);
                }
                format!("{open}{}{close}", parts.join(", "))
            }
            v => self.text(v)?,
        })
    }
}
