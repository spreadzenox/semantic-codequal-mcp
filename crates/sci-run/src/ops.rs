//! The common library, one implementation for every language.
use crate::interp::{range_len, Args, M};
use crate::library::F;
use crate::regex::Regex;
use crate::rules::{Fail, Truth};
use crate::value::*;
use crate::world::{hash_str, kind, P};
use sci_uast::{Lang, NodeId, Op};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::rc::Rc;

const ITEMS: usize = 4_000;

impl M<'_> {
    fn named(&mut self, args: &Args, name: &str) -> Option<V> {
        let name = self.names.id(name);
        args.named.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone())
    }

    fn str(&mut self, v: &V) -> Res<Rc<str>> {
        match self.need(v, kind::STR, kind::STR)? {
            V::Str(s) => Ok(s),
            v if v.is_null() => self.fail(Fail::Null),
            _ => self.fail(Fail::Type),
        }
    }

    fn integer(&mut self, v: &V) -> Res<i128> {
        match self.need(v, kind::INT | kind::BOOL, kind::INT)? {
            V::Int(i) => Ok(i),
            V::Bool(b) => Ok(b as i128),
            V::Float(f) if f == f.trunc() && f.abs() < 1e18 && self.r.lang != Lang::Python => Ok(f as i128),
            _ => self.fail(Fail::Type),
        }
    }

    /// The items of a list the caller will change, with its place in the heap.
    fn own_list(&mut self, v: &V) -> Res<(Id, Vec<V>)> {
        let c = self.need(v, kind::LIST, kind::LIST)?;
        if let V::Ref(id) = c {
            if let Obj::List(items) = self.obj(id) {
                return Ok((id, items.clone()));
            }
        }
        self.fail(if c.is_null() { Fail::Null } else { Fail::Type })
    }

    fn keep(&mut self, id: Id, items: Vec<V>) -> Res<()> {
        self.memory(16)?;
        match self.touch(id) {
            Obj::List(old) | Obj::Set(old) => {
                *old = items;
                Ok(())
            }
            _ => self.fail(Fail::Type),
        }
    }

    fn member(&mut self, items: &[V], v: &V) -> Res<Option<usize>> {
        for (i, item) in items.iter().enumerate() {
            if self.eq(item, v)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    fn distinct(&mut self, items: Vec<V>) -> Res<Vec<V>> {
        let mut out: Vec<V> = Vec::new();
        for v in items {
            if self.member(&out, &v)?.is_none() {
                out.push(v);
            }
        }
        Ok(out)
    }

    fn less(&mut self, a: &V, b: &V) -> Res<bool> {
        Ok(self.order(a, b)? == Some(Ordering::Less))
    }

    /// Stable. Written here because the comparison can fail, and because the
    /// standard sort may panic on an order that is not one.
    fn sorted(&mut self, items: Vec<V>, key: Option<V>, reverse: bool) -> Res<Vec<V>> {
        let mut keyed: Vec<(V, V)> = Vec::new();
        for v in items {
            let k = match &key {
                Some(f) if !f.is_null() => self.call(f, Args::of(vec![v.clone()]))?,
                _ => v.clone(),
            };
            keyed.push((k, v));
        }
        let mut out: Vec<(V, V)> = Vec::new();
        for item in keyed {
            let (mut lo, mut hi) = (0, out.len());
            while lo < hi {
                let mid = (lo + hi) / 2;
                let before = if reverse { self.less(&out[mid].0, &item.0)? } else { self.less(&item.0, &out[mid].0)? };
                if before {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            out.insert(lo, item);
        }
        Ok(out.into_iter().map(|(_, v)| v).collect())
    }

    /// Sort with a comparison function: `(a, b) => a - b`.
    fn sorted_by(&mut self, items: Vec<V>, f: &V) -> Res<Vec<V>> {
        let mut out: Vec<V> = Vec::new();
        for item in items {
            let mut at = out.len();
            while at > 0 {
                let o = self.call(f, Args::of(vec![item.clone(), out[at - 1].clone()]))?;
                let o = self.look(&o)?;
                if !matches!(self.number(&o), Some(n) if n < 0.0) {
                    break;
                }
                at -= 1;
            }
            out.insert(at, item);
        }
        Ok(out)
    }

    fn arity(&self, f: &V) -> usize {
        match f {
            V::Ref(id) => match self.obj(*id) {
                Obj::Closure(c) => {
                    let tree = self.progs[c.prog as usize].tree;
                    tree.with_role(c.node, sci_uast::Role::Param).count()
                }
                _ => 1,
            },
            _ => 1,
        }
    }

    /// Call a function given to `map`, `filter`…: JavaScript also passes the index.
    fn visit(&mut self, f: &V, v: V, i: usize) -> Res<V> {
        let args = if self.arity(f) > 1 && matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript) {
            vec![v, V::Int(i as i128)]
        } else {
            vec![v]
        };
        self.call(f, Args::of(args))
    }

    fn best(&mut self, args: Args, wanted: Ordering) -> Res<V> {
        let key = self.named(&args, "key").filter(|k| !k.is_null());
        let default = self.named(&args, "default");
        let all = if args.pos.len() == 1 { self.drain(&args.pos[0])? } else { args.pos.clone() };
        let mut best: Option<(V, V)> = None;
        for v in all {
            let k = match &key {
                Some(f) => self.call(f, Args::of(vec![v.clone()]))?,
                None => v.clone(),
            };
            let better = match &best {
                None => true,
                Some((b, _)) => self.order(&k, b)? == Some(wanted),
            };
            if better {
                best = Some((k, v));
            }
        }
        match (best, default) {
            (Some((_, v)), _) => {
                // The winner is one of its operands: known when it is a number.
                let known = self.look(&v)?;
                Ok(if matches!(known, V::Int(_) | V::Float(_)) { known } else { v })
            }
            (None, Some(d)) => Ok(d),
            (None, None) if self.r.lang == Lang::Python => self.fail(Fail::Value),
            _ => Ok(V::Null),
        }
    }

    fn pure(&mut self, name: &str, args: Args, site: NodeId) -> Res<V> {
        let callee = self.global(name);
        self.ask(callee, args, false, site)
    }

    fn iterator(&mut self, state: Iter) -> Res<V> {
        self.alloc(Obj::Iter(state))
    }

    /// A lazy sequence where the language has one, a list elsewhere.
    fn lazy(&mut self, state: Iter) -> Res<V> {
        let it = self.iterator(state)?;
        if matches!(self.r.lang, Lang::Python | Lang::Rust) {
            return Ok(it);
        }
        let items = self.drain(&it)?;
        self.list(items)
    }

    fn strings(&mut self, parts: Vec<String>) -> Res<V> {
        let parts = parts.into_iter().map(|p| V::Str(p.into())).collect();
        self.list(parts)
    }

    /// Characters of a set of characters to strip; white space by default.
    fn stripper(&mut self, args: &Args) -> Res<Option<Vec<char>>> {
        Ok(match args.pos.get(1) {
            Some(v) if !self.look(v)?.is_null() => Some(self.str(v)?.chars().collect()),
            _ => None,
        })
    }

    fn position_of(&mut self, args: &Args, last: bool) -> Res<i128> {
        let (s, t) = (self.str(&args.pos[0])?, self.str(&args.pos[1])?);
        let lo = args.pos.get(2).cloned().unwrap_or(V::Null);
        let hi = args.pos.get(3).cloned().unwrap_or(V::Null);
        let (chars, t) = (self.letters(&s), self.letters(&t));
        if let (V::Int(i), false) = (self.look(&lo)?, last) {
            if i > chars.len() as i128 {
                return Ok(-1);
            }
        }
        let (lo, hi) = self.bounds(&lo, &hi, chars.len())?;
        self.tick(chars.len() as u64 / 8)?;
        let mut at = (lo..=hi).filter(|i| i + t.len() <= hi && chars[*i..].starts_with(&t));
        Ok((if last { at.next_back() } else { at.next() }).map_or(-1, |i| i as i128))
    }

    fn affix(&mut self, args: &Args, end: bool) -> Res<V> {
        let s = self.str(&args.pos[0])?;
        let mut tests = Vec::new();
        match self.need(&args.pos[1], kind::STR | kind::TUPLE | kind::LIST, kind::STR)? {
            V::Str(t) => tests.push(t),
            c @ V::Ref(_) => {
                for t in self.drain(&c)? {
                    tests.push(self.str(&t)?);
                }
            }
            c => return self.fail(if c.is_null() { Fail::Null } else { Fail::Type }),
        }
        if let V::Sym(id) = &args.pos[0] {
            // Strings that do start this way, some longer.
            for t in tests.iter().take(4) {
                let longer = if end { format!("a{t}") } else { format!("{t}a") };
                self.world.want(*id, &V::Str(t.clone()));
                self.world.want(*id, &V::Str(longer.into()));
            }
        }
        let mut part = s.clone();
        if let Some(from) = args.pos.get(2) {
            let hi = args.pos.get(3).cloned().unwrap_or(V::Null);
            if let V::Int(i) = self.look(from)? {
                if i > self.letters(&s).len() as i128 {
                    return Ok(V::Bool(false));
                }
            }
            let V::Str(cut) = self.slice(&V::Str(s), from, &hi, &V::Null)? else { return self.fail(Fail::Type) };
            part = cut;
        }
        Ok(V::Bool(tests.iter().any(|t| if end { part.ends_with(&**t) } else { part.starts_with(&**t) })))
    }

    fn split(&mut self, args: &Args) -> Res<V> {
        let s = self.str(&args.pos[0])?;
        let sep = match args.pos.get(1).cloned().or_else(|| self.named(args, "sep")) {
            Some(v) if !self.look(&v)?.is_null() => Some(self.look(&v)?),
            _ => None,
        };
        let limit = match args.pos.get(2).cloned().or_else(|| self.named(args, "maxsplit")) {
            // In C# the third argument may be options, not a count: only a number counts.
            Some(v) if self.r.lang == Lang::CSharp && !matches!(self.look(&v)?, V::Int(_)) => None,
            Some(v) => usize::try_from(self.integer(&v)?).ok(),
            None => None,
        };
        let sep = match sep {
            None if matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript) => return self.strings(vec![s.to_string()]),
            None => None,
            Some(V::Str(sep)) if self.r.lang == Lang::Ruby && &*sep == " " => None,
            Some(V::Str(sep)) => Some(sep),
            Some(other) => {
                let callee = Args::of(vec![V::Str(s), other]);
                return self.pure("split", callee, 0);
            }
        };
        let mut parts: Vec<String> = match (&sep, limit) {
            (None, None) => s.split_whitespace().map(str::to_owned).collect(),
            (None, Some(n)) => {
                let mut out = Vec::new();
                let mut rest = s.trim_start();
                while !rest.is_empty() {
                    if out.len() == n {
                        out.push(rest.to_owned());
                        break;
                    }
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    out.push(rest[..end].to_owned());
                    rest = rest[end..].trim_start();
                }
                out
            }
            (Some(sep), _) if sep.is_empty() => {
                if self.r.lang == Lang::Python {
                    return self.fail(Fail::Value);
                }
                self.no_pair(&s)?;
                s.chars().map(String::from).collect()
            }
            (Some(sep), None) => s.split(&**sep).map(str::to_owned).collect(),
            (Some(sep), Some(n)) if self.r.lang == Lang::Python => s.splitn(n + 1, &**sep).map(str::to_owned).collect(),
            (Some(sep), Some(n)) => s.split(&**sep).take(n).map(str::to_owned).collect(),
        };
        if self.r.lang == Lang::Ruby {
            while parts.last().is_some_and(String::is_empty) {
                parts.pop();
            }
        }
        self.strings(parts)
    }

    fn join(&mut self, sep: &V, items: &V) -> Res<V> {
        let sep = self.str(sep)?;
        let mut out = String::new();
        for (i, v) in self.drain(items)?.into_iter().enumerate() {
            if i > 0 {
                out.push_str(&sep);
            }
            if matches!(self.r.lang, Lang::Python | Lang::Go | Lang::Rust) {
                out.push_str(&self.str(&v)?);
            } else if !self.look(&v)?.is_null() {
                out.push_str(&self.text(&v)?);
            }
            self.memory(16)?;
        }
        self.string(out)
    }

    fn put_all(&mut self, id: Id, from: &V) -> Res<()> {
        let c = self.need(from, kind::MAP | kind::LIST, kind::MAP)?;
        if let V::Ref(r) = &c {
            if let Obj::Map(items, _) = self.obj(*r).clone() {
                for (k, v) in items {
                    self.put(id, k, v)?;
                }
                return Ok(());
            }
        }
        for pair in self.drain(&c)? {
            if let V::Sym(p) = &pair {
                // An unknown element of a map literal is a pair.
                if self.world.hint(*p).kinds == 0 {
                    self.learn(*p, |h| {
                        h.kinds = kind::TUPLE;
                        h.arity = 2;
                    })?;
                }
            }
            let kv = self.drain(&pair)?;
            let [k, v] = &kv[..] else { return self.fail(Fail::Value) };
            self.put(id, k.clone(), v.clone())?;
        }
        Ok(())
    }

    fn map_items(&mut self, v: &V) -> Res<(Id, Vec<(V, V)>)> {
        let c = self.need(v, if self.r.lang == Lang::Php { kind::MAP | kind::LIST } else { kind::MAP }, kind::MAP)?;
        if let V::Ref(id) = c {
            match self.obj(id).clone() {
                Obj::Map(items, _) if self.sorts_keys() => return Ok((id, self.sorted_pairs(items)?)),
                Obj::Map(items, _) => return Ok((id, items)),
                // A PHP array is both.
                Obj::List(items) => return Ok((id, items.into_iter().enumerate().map(|(i, v)| (V::Int(i as i128), v)).collect())),
                Obj::Object(None, fields) => {
                    return Ok((id, fields.into_iter().map(|(n, v)| (V::Str(self.names.text(n)), v)).collect()))
                }
                _ => {}
            }
        }
        self.fail(if c.is_null() { Fail::Null } else { Fail::Type })
    }

    /// Maps and sets kept in the order of their keys, or in none.
    pub fn sorts_keys(&self) -> bool {
        matches!(self.r.lang, Lang::Rust | Lang::Cpp | Lang::Go)
    }

    pub fn sorted_pairs(&mut self, items: Vec<(V, V)>) -> Res<Vec<(V, V)>> {
        let mut out: Vec<(V, V)> = Vec::new();
        for (k, v) in items {
            let k = self.look(&k)?;
            if !matches!(k, V::Int(_) | V::Str(_)) {
                out.push((k, v));
                continue;
            }
            let mut at = out.len();
            while at > 0 && self.order(&k, &out[at - 1].0.clone())? == Some(std::cmp::Ordering::Less) {
                at -= 1;
            }
            out.insert(at, (k, v));
        }
        Ok(out)
    }

    fn int_of(&mut self, v: &V, base: Option<&V>) -> Res<V> {
        let c = self.need(v, kind::NUM | kind::STR, kind::STR)?;
        let radix = match base {
            Some(b) => self.integer(b)? as u32,
            None => 10,
        };
        match &c {
            V::Int(_) => Ok(c),
            V::Bool(b) => Ok(V::Int(*b as i128)),
            V::Float(f) if f.is_finite() && f.abs() < 1e30 => Ok(V::Int(*f as i128)),
            V::Str(s) if (2..=36).contains(&radix) => {
                if let V::Sym(id) = v {
                    for n in ["3", "10", " 7 ", "-2"] {
                        self.world.want(*id, &V::str(n));
                    }
                }
                let clean = s.trim().replace('_', "");
                match i128::from_str_radix(&clean, radix) {
                    Ok(i) => Ok(V::Int(i)),
                    Err(_) => self.fail(Fail::Value),
                }
            }
            V::Ref(id) => match self.obj(*id) {
                Obj::Frac(n, d) => Ok(V::Int(n / d)),
                _ => self.fail(Fail::Type),
            },
            _ => self.fail(Fail::Type),
        }
    }

    fn round_to(&mut self, v: &V, f: F) -> Res<V> {
        Ok(match self.need(v, kind::NUM, kind::INT)? {
            V::Int(i) => V::Int(i),
            V::Bool(b) => V::Int(b as i128),
            V::Float(x) if x.is_finite() && x.abs() < 1e30 => {
                let y = match f {
                    F::Floor => x.floor(),
                    F::Ceil => x.ceil(),
                    F::Trunc => x.trunc(),
                    _ if self.r.lang == Lang::Python => x.round_ties_even(),
                    _ if self.r.lang == Lang::JavaScript => (x + 0.5).floor(),
                    _ => x.round(),
                };
                if matches!(self.r.lang, Lang::Python | Lang::Ruby | Lang::JavaScript | Lang::TypeScript) {
                    V::Int(y as i128)
                } else {
                    V::Float(y)
                }
            }
            V::Ref(id) => match self.obj(id) {
                Obj::Frac(n, d) => V::Int(if f == F::Ceil { -(-n).div_euclid(*d) } else { n.div_euclid(*d) }),
                _ => return self.fail(Fail::Type),
            },
            _ => return self.fail(Fail::Type),
        })
    }

    /// `"%s: %d" % (a, b)` and `sprintf`.
    pub fn printf(&mut self, format: &str, args: &V) -> Res<V> {
        let c = self.look(args)?;
        let tuple = matches!(&c, V::Ref(id) if matches!(self.obj(*id), Obj::Tuple(_)));
        let items = if tuple { self.drain(&c)? } else { vec![args.clone()] };
        let mut next = items.into_iter();
        let mut out = String::new();
        let mut chars = format.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                out.push(ch);
                continue;
            }
            if chars.peek() == Some(&'%') {
                chars.next();
                out.push('%');
                continue;
            }
            if chars.peek() == Some(&'(') {
                let name: String = chars.by_ref().skip(1).take_while(|c| *c != ')').collect();
                let v = self.index(args, &V::str(&name))?;
                chars.next();
                out.push_str(&self.text(&v)?);
                continue;
            }
            let mut spec = String::new();
            let ty = loop {
                match chars.next() {
                    Some(c) if c.is_ascii_digit() || matches!(c, '-' | '.' | '+' | ' ' | '#') => spec.push(c),
                    Some(c) => break c,
                    None => return self.fail(Fail::Value),
                }
            };
            let Some(v) = next.next() else { return self.fail(Fail::Type) };
            let v = self.look(&v)?;
            let spec = match spec.strip_prefix('-') {
                Some(s) => format!("<{s}"),
                None if ty == 's' && !spec.is_empty() && !spec.starts_with('.') => format!(">{spec}"),
                None => spec,
            };
            let (text, spec) = match ty {
                's' | 'v' => (self.text(&v)?, spec),
                'r' | 'q' => (self.repr(&v, 0)?, spec),
                'd' | 'i' | 'u' => match self.need(&v, kind::NUM, kind::INT)? {
                    V::Int(i) => (i.to_string(), spec),
                    V::Float(f) => ((f as i128).to_string(), spec),
                    V::Bool(b) => ((b as u8).to_string(), spec),
                    _ => return self.fail(Fail::Type),
                },
                't' => (self.text(&v)?, spec),
                c => (self.text(&v)?, format!("{spec}{c}")),
            };
            match crate::text::padded(&v, text, &spec) {
                Some(t) => out.push_str(&t),
                None => {
                    let done = self.pure("format", Args::of(vec![v, V::str(&format!("{spec}%{ty}"))]), 0)?;
                    out.push_str(&self.text(&done)?);
                }
            }
        }
        if tuple && next.next().is_some() {
            return self.fail(Fail::Type);
        }
        self.string(out)
    }

    /// `"{} {name:>4}".format(…)` and Rust's `format!`.
    fn format(&mut self, args: Args) -> Res<V> {
        let f = self.str(&args.pos[0])?;
        let mut out = String::new();
        let mut next = 0;
        let mut rest = &*f;
        while let Some(at) = rest.find(['{', '}']) {
            out.push_str(&rest[..at]);
            let c = &rest[at..=at];
            if rest[at + 1..].starts_with(c) {
                out.push_str(c);
                rest = &rest[at + 2..];
                continue;
            }
            let Some(end) = rest[at..].find('}').filter(|_| c == "{") else { return self.fail(Fail::Value) };
            let hole = &rest[at + 1..at + end];
            if hole.contains('{') {
                return Err(Stop::Unsupported("nested format".into()));
            }
            rest = &rest[at + end + 1..];
            let (name, spec) = hole.split_once(':').unwrap_or((hole, ""));
            let (name, conv) = name.split_once('!').unwrap_or((name, ""));
            let split = name.find(['.', '[']).unwrap_or(name.len());
            let (head, path) = name.split_at(split);
            let mut v = if head.is_empty() {
                next += 1;
                args.pos.get(next).cloned()
            } else if let Ok(i) = head.parse::<usize>() {
                args.pos.get(i + 1).cloned()
            } else {
                self.named(&args, head)
            };
            for part in path.split(['.', '[']).filter(|p| !p.is_empty()) {
                let Some(from) = v else { break };
                v = Some(match part.strip_suffix(']') {
                    Some(key) => {
                        let key = key.parse().map_or_else(|_| V::str(key), V::Int);
                        self.index(&from, &key)?
                    }
                    None => {
                        let part = self.names.id(part);
                        self.attr(&from, part)?
                    }
                });
            }
            let Some(v) = v else {
                return if self.r.lang == Lang::Rust { Err(Stop::Unsupported("captured name".into())) } else { self.fail(Fail::Index) };
            };
            let debug = conv == "r" || spec.ends_with('?');
            let text = if debug { self.repr(&v, 0)? } else { self.text(&v)? };
            let v = self.look(&v)?;
            match crate::text::padded(&v, text, spec.trim_end_matches('?')) {
                Some(t) => out.push_str(&t),
                None => {
                    let done = self.pure("format", Args::of(vec![v, V::str(spec)]), 0)?;
                    out.push_str(&self.text(&done)?);
                }
            }
        }
        out.push_str(rest);
        self.string(out)
    }

    fn regex(&mut self, v: &V, flags: Option<V>) -> Res<Option<Rc<Regex>>> {
        let c = self.look(v)?;
        match &c {
            V::Ref(id) => match self.obj(*id) {
                Obj::Regex(r) => Ok(Some(r.clone())),
                _ => Ok(None),
            },
            V::Str(s) => {
                let mut on = String::new();
                if let Some(flags) = flags {
                    match self.look(&flags)? {
                        V::Int(0) => {}
                        V::Sym(id) => match &*self.type_name(id) {
                            "I" | "IGNORECASE" => on.push('i'),
                            "S" | "DOTALL" => on.push('s'),
                            "M" | "MULTILINE" => on.push('m'),
                            _ => return Ok(None),
                        },
                        _ => return Ok(None),
                    }
                }
                Ok(Regex::new(s, &on).map(Rc::new))
            }
            _ => Ok(None),
        }
    }

    fn found(&mut self, re: &Rc<Regex>, s: &Rc<str>, groups: Vec<Option<(usize, usize)>>) -> Res<V> {
        self.alloc(Obj::Match(s.clone(), groups, re.names.clone()))
    }

    /// Regular expressions of Python; `None` when this engine cannot read them.
    fn re(&mut self, f: F, args: &Args) -> Res<Option<V>> {
        let Some(pattern) = args.pos.first() else { return self.fail(Fail::Type) };
        let named = self.named(args, "flags");
        let compiled = matches!(self.look(pattern)?, V::Ref(_));
        let flags = match f {
            F::ReCompile => args.pos.get(1).cloned().or(named),
            F::ReSub | F::ReSplit | F::ReEscape => named,
            _ if compiled => None,
            _ => args.pos.get(2).cloned().or(named),
        };
        if f == F::ReEscape {
            let s = self.str(pattern)?;
            let mut out = String::new();
            for c in s.chars() {
                if "()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c".contains(c) {
                    out.push('\\');
                }
                out.push(c);
            }
            return self.string(out).map(Some);
        }
        let Some(re) = self.regex(pattern, flags)? else { return Ok(None) };
        if f == F::ReCompile {
            return self.alloc(Obj::Regex(re)).map(Some);
        }
        let at = if f == F::ReSub { 2 } else { 1 };
        let Some(text) = args.pos.get(at) else { return self.fail(Fail::Type) };
        if let V::Sym(id) = text {
            // Strings this expression is likely to accept.
            for s in re.samples() {
                self.world.want(*id, &V::Str(s.into()));
            }
        }
        let s = self.str(text)?;
        self.no_pair(&s)?;
        let chars: Vec<char> = s.chars().collect();
        let start = match (compiled, args.pos.get(at + 1)) {
            (true, Some(v)) if f != F::ReSub && f != F::ReSplit => (self.integer(v)?.max(0) as usize).min(chars.len()),
            _ => 0,
        };
        let mut fuel = 200_000u32;
        let mut run = |m: &mut Self, from: usize, anchored: bool, full: bool| -> Res<Option<Vec<Option<(usize, usize)>>>> {
            let before = fuel;
            let out = stacker::maybe_grow(1 << 20, 8 << 20, || re.find(&chars, from, anchored, full, &mut fuel));
            m.tick(((before - fuel) / 8) as u64)?;
            if fuel == 0 { Err(Stop::Limit("regular expression")) } else { Ok(out) }
        };
        let one = |m: &mut Self, g: Option<Vec<Option<(usize, usize)>>>| match g {
            Some(g) => m.found(&re, &s, g).map(Some),
            None => Ok(Some(V::Null)),
        };
        match f {
            F::ReMatch => {
                let g = run(self, start, true, false)?;
                return one(self, g);
            }
            F::ReFull => {
                let g = run(self, start, true, true)?;
                return one(self, g);
            }
            F::ReSearch => {
                let g = run(self, start, false, false)?;
                return one(self, g);
            }
            _ => {}
        }
        let mut all = Vec::new();
        let mut from = start;
        while from <= chars.len() {
            let Some(g) = run(self, from, false, false)? else { break };
            let (a, b) = g[0].unwrap_or((from, from));
            all.push(g);
            from = if b == a { b + 1 } else { b };
        }
        let part = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
        Ok(Some(match f {
            F::ReFindIter => {
                let mut out = VecDeque::new();
                for g in all {
                    out.push_back(self.found(&re, &s, g)?);
                }
                self.iterator(Iter::Buf(out, false))?
            }
            F::ReFindAll => {
                let mut out = Vec::new();
                for g in all {
                    let text = |g: Option<(usize, usize)>| V::Str(g.map_or(String::new(), |(a, b)| part(a, b)).into());
                    out.push(match g.len() {
                        1 => text(g[0]),
                        2 => text(g[1]),
                        _ => self.alloc(Obj::Tuple(g[1..].iter().map(|g| text(*g)).collect()))?,
                    });
                }
                self.list(out)?
            }
            F::ReSplit => {
                let mut out = Vec::new();
                let mut last = 0;
                for g in all {
                    let (a, b) = g[0].unwrap_or((0, 0));
                    out.push(V::Str(part(last, a).into()));
                    out.extend(g[1..].iter().map(|g| g.map_or(V::Null, |(a, b)| V::Str(part(a, b).into()))));
                    last = b;
                }
                out.push(V::Str(part(last, chars.len()).into()));
                self.list(out)?
            }
            _ => {
                let with = args.pos[1].clone();
                let limit = match args.pos.get(3).cloned().or_else(|| self.named(args, "count")) {
                    Some(v) => self.integer(&v)?,
                    None => 0,
                };
                let mut out = String::new();
                let mut last = 0;
                for (i, g) in all.into_iter().enumerate() {
                    if limit > 0 && i as i128 >= limit {
                        break;
                    }
                    let (a, b) = g[0].unwrap_or((0, 0));
                    out.push_str(&part(last, a));
                    last = b;
                    match self.look(&with)? {
                        V::Str(t) => {
                            // `\1` and `\g<1>`.
                            let mut t = t.chars().peekable();
                            while let Some(c) = t.next() {
                                if c != '\\' {
                                    out.push(c);
                                    continue;
                                }
                                match t.next() {
                                    Some(d) if d.is_ascii_digit() => {
                                        if let Some(Some((a, b))) = g.get(d as usize - 48) {
                                            out.push_str(&part(*a, *b));
                                        }
                                    }
                                    Some('n') => out.push('\n'),
                                    Some('\\') => out.push('\\'),
                                    _ => return Ok(None),
                                }
                            }
                        }
                        _ => {
                            let m = self.found(&re, &s, g)?;
                            let v = self.call(&with, Args::of(vec![m]))?;
                            out.push_str(&self.str(&v)?);
                        }
                    }
                }
                out.push_str(&part(last, chars.len()));
                self.string(out)?
            }
        }))
    }

    fn group(&mut self, m: &V, which: Option<&V>) -> Res<Option<(usize, usize)>> {
        let V::Ref(id) = self.look(m)? else { return self.fail(Fail::Type) };
        let Obj::Match(_, groups, names) = self.obj(id).clone() else { return self.fail(Fail::Type) };
        let i = match which {
            None => 0,
            Some(v) => match self.look(v)? {
                V::Int(i) => usize::try_from(i).unwrap_or(usize::MAX),
                V::Str(s) => names.iter().find(|(n, _)| *n == *s).map_or(usize::MAX, |(_, i)| *i),
                _ => usize::MAX,
            },
        };
        match groups.get(i) {
            Some(g) => Ok(*g),
            None => self.fail(Fail::Index),
        }
    }

    fn matched(&mut self, m: &V, g: Option<(usize, usize)>) -> Res<V> {
        let V::Ref(id) = self.look(m)? else { return self.fail(Fail::Type) };
        let Obj::Match(s, ..) = self.obj(id) else { return self.fail(Fail::Type) };
        Ok(g.map_or(V::Null, |(a, b)| V::Str(s.chars().skip(a).take(b - a).collect::<String>().into())))
    }

    pub fn lib(&mut self, f: F, args: Args, site: NodeId) -> Res<V> {
        match self.before() {
            None => self.lib_in(f, args, site),
            before => {
                let seen = Args::of(args.pos.clone());
                let n = self.before_size(f, &seen);
                let out = self.lib_in(f, args, site)?;
                self.charge(before, f, &seen, n);
                self.walked(f, &seen, site);
                Ok(out)
            }
        }
    }

    fn lib_in(&mut self, f: F, mut args: Args, site: NodeId) -> Res<V> {
        use F::*;
        self.tick(1)?;
        // Every operation but a few needs its receiver.
        if f == JoinRev && args.pos.len() == 1 {
            args.pos.push(V::str(if self.r.lang == Lang::Ruby { "" } else { "," }));
        }
        let least = match f {
            NewStr | TStr | TInt | TFloat | TBool | TList | TTuple | TSet | TDict | TBytes | TObject | TNumber | Zip
            | ZipLongest | Chain | Cnt | Counter | DefaultDict | Product | NewErr => 0,
            Contains | IsInstance | GetAttr | HasAttr | SetAttr | OrElse | DivMod | Join | JoinRev | SplitRev | StartsWith
            | EndsWith | Find | RFind | StrIndex | Repeat | PadStart | PadEnd | Center | ZFill | Partition
            | RPartition | RemovePrefix | RemoveSuffix | Push | PushFront | Extend | Remove | Index | IndexOf | Map
            | MapRev | Filter | Reject | FilterRev | Each | ReduceRev | FindWhere | FindIndexWhere | FlatMap | Take | Drop
            | TakeWhile | DropWhile | Get | Has | HasValue | Delete | PopKey | SetDefault | Update | Add | Discard
            | Cast | ReFull | ReSearch | ReFindIter | ReFindAll | ReMatch | ReSplit | OpEq | OpNe | OpLt | OpLe | OpGt
            | OpGe | OpAdd | OpSub | OpMul | Pow | IsSubset | IsSuperset | IsDisjoint | Same | SortBy | MinBy
            | MaxBy | GroupByMap | ISlice | IntDivF | StrPos | InArray | HasRev => 2,
            Downto | Upto | Replace | ReplaceFirst | Insert | SetKey | Clamp | FoldInit | ReSub => 3,
            _ => 1,
        };
        if args.pos.len() < least {
            return self.fail(Fail::Type);
        }
        let a = args.pos.first().cloned().unwrap_or(V::Null);
        let b = args.pos.get(1).cloned().unwrap_or(V::Null);
        let c = args.pos.get(2).cloned().unwrap_or(V::Null);
        let null = Ok(V::Null);
        match f {
            // types
            NewStr => Ok(V::str("")),
            TStr => match args.pos.is_empty() {
                true => Ok(V::str("")),
                false => {
                    let s = self.text(&a)?;
                    self.string(s)
                }
            },
            TInt => if args.pos.is_empty() { Ok(V::Int(0)) } else { self.int_of(&a, args.pos.get(1)) },
            ParseInt => {
                let s = self.text(&a)?;
                let s = s.trim();
                let end = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *i == 0 && *c == '-')).map_or(s.len(), |(i, _)| i);
                Ok(match s[..end].parse() {
                    Ok(i) => V::Int(i),
                    Err(_) if self.r.truth == Truth::Scalars => V::Float(f64::NAN),
                    Err(_) => V::Int(0),
                })
            }
            TFloat | TNumber => {
                let v = self.need(&a, kind::NUM | kind::STR, kind::INT)?;
                match &v {
                    V::Str(s) if f == TNumber => Ok(self.to_number(s)),
                    V::Str(s) => match s.trim().parse::<f64>() {
                        Ok(x) => Ok(V::Float(x)),
                        Err(_) => self.fail(Fail::Value),
                    },
                    v => match self.number(v) {
                        Some(x) => Ok(self.float(x)),
                        None if args.pos.is_empty() => Ok(V::Float(0.0)),
                        None => self.fail(Fail::Type),
                    },
                }
            }
            TBool => Ok(V::Bool(!args.pos.is_empty() && self.truthy(&a)?)),
            TList | Collect if f != TList || !args.pos.is_empty() => {
                let c = self.look(&a)?;
                match self.kind(&c) {
                    kind::MAP if f != TList => {
                        let (id, items) = self.map_items(&c)?;
                        let default = match self.obj(id) {
                            Obj::Map(_, d) => d.clone(),
                            _ => None,
                        };
                        self.alloc(Obj::Map(items, default))
                    }
                    kind::SET if f != TList => {
                        let items = self.drain(&c)?;
                        self.alloc(Obj::Set(items))
                    }
                    kind::TUPLE if f != TList => Ok(c),
                    kind::STR | kind::INT | kind::FLOAT | kind::BOOL if f != TList => Ok(c),
                    kind::OBJ if f != TList => {
                        if self.r.lang == Lang::Python { self.pure("copy", args, site) } else { Ok(a) }
                    }
                    _ => {
                        let items = self.drain(&a)?;
                        self.list(items)
                    }
                }
            }
            TList => self.list(vec![]),
            TTuple => {
                let items = if args.pos.is_empty() { vec![] } else { self.drain(&a)? };
                self.alloc(Obj::Tuple(items))
            }
            TSet => {
                let items = if args.pos.is_empty() { vec![] } else { self.drain(&a)? };
                // In Python a list, a map or a set cannot go into a set.
                if self.r.lang == Lang::Python {
                    for item in &items {
                        let held = self.look(item)?;
                        if let V::Ref(id) = held {
                            if matches!(self.obj(id), Obj::List(_) | Obj::Map(..) | Obj::Set(_)) {
                                return Err(Stop::Raise(Raise { ty: self.r.error(Fail::Type).into(), value: V::Null, domain: false }));
                            }
                        }
                    }
                }
                let items = self.distinct(items)?;
                self.alloc(Obj::Set(items))
            }
            TDict if self.r.lang == Lang::Ruby && args.pos.len() == 1 => {
                // `Hash.new(0)`, `Hash.new { |h, k| … }`
                let block = matches!(self.look(&a)?, V::Ref(id) if matches!(self.obj(id), Obj::Closure(_)));
                let make = if block { a } else { self.alloc(Obj::Partial(V::Lib(Identity), vec![a], vec![]))? };
                self.alloc(Obj::Map(vec![], Some(make)))
            }
            TDict => {
                let map = self.alloc(Obj::Map(vec![], None))?;
                if let V::Ref(id) = map {
                    if !args.pos.is_empty() && !self.look(&a)?.is_null() {
                        self.put_all(id, &a)?;
                    }
                    for (n, v) in std::mem::take(&mut args.named) {
                        let k = V::Str(self.names.text(n));
                        self.put(id, k, v)?;
                    }
                }
                Ok(map)
            }
            TBytes => match self.look(&a)? {
                V::Str(s) => Ok(V::Bytes(s.as_bytes().into())),
                V::Bytes(b) => Ok(V::Bytes(b)),
                _ => Err(Stop::Unsupported("bytes".into())),
            },
            TObject => {
                let class = V::Lib(TObject);
                self.alloc(Obj::Object(Some(class), vec![]))
            }
            TType => {
                let v = self.look(&a)?;
                Ok(V::Lib(match self.kind(&v) {
                    kind::BOOL => TBool,
                    kind::INT => TInt,
                    kind::FLOAT => TFloat,
                    kind::STR => TStr,
                    kind::BYTES => TBytes,
                    kind::LIST => TList,
                    kind::TUPLE => TTuple,
                    kind::SET => TSet,
                    kind::MAP => TDict,
                    _ => match v {
                        V::Sym(id) => {
                            if let P::Call(callee, ..) = self.world.node(id) {
                                // `type(T(…))` is `T` for a type; for a function nobody knows.
                                if self.type_name(callee).starts_with(|c: char| c.is_uppercase()) {
                                    return Ok(V::Sym(callee));
                                }
                            }
                            let class = self.names.id("__class__");
                            return Ok(V::Sym(self.path(P::Attr(id, class, 0))));
                        }
                        _ => TObject,
                    },
                }))
            }

            // any
            Len => {
                let v = self.need(&a, kind::STR | kind::BYTES | kind::SEQ | kind::OBJ, kind::LIST)?;
                Ok(V::Int(match &v {
                    V::Str(s) => match self.r.unit {
                        crate::rules::Unit::Char => s.chars().count(),
                        crate::rules::Unit::Utf16 => s.encode_utf16().count(),
                        crate::rules::Unit::Byte => s.len(),
                    },
                    V::Bytes(b) => b.len(),
                    V::Sym(id) => self.world.length(*id),
                    V::Ref(id) => match self.obj(*id) {
                        Obj::List(v) | Obj::Tuple(v) | Obj::Set(v) => v.len(),
                        Obj::Map(v, _) => v.len(),
                        Obj::Range(a, b, c) => range_len(*a, *b, *c),
                        Obj::Object(None, f) => f.len(),
                        _ => return self.fail(Fail::Type),
                    },
                    v => return self.fail(if v.is_null() { Fail::Null } else { Fail::Type }),
                } as i128))
            }
            IsEmpty => {
                let v = self.look(&a)?;
                if v.is_null() {
                    return Ok(V::Bool(true));
                }
                let n = self.lib(Len, args, site)?;
                Ok(V::Bool(matches!(n, V::Int(0))))
            }
            Contains => Ok(V::Bool(self.contains(&a, &b)?)),
            Repr => {
                let s = self.repr(&a, 0)?;
                self.string(s)
            }
            IsInstance => Ok(V::Bool(self.instance(&a, &b)?)),
            GetAttr | HasAttr => {
                let name = self.str(&b)?;
                let id = self.names.id(&name);
                let v = self.look(&a)?;
                let has = match &v {
                    V::Sym(p) => {
                        // The world decides which optional attributes exist.
                        if let V::Sym(p) = &a {
                            if self.world.hint(*p).kinds == 0 {
                                self.learn(*p, |h| h.kinds |= kind::OBJ)?;
                            }
                        }
                        c.is_null() && f == GetAttr && args.pos.len() < 3 || self.exists(*p, hash_str(&name) ^ 0x5a5a)
                    }
                    V::Ref(r) => match self.obj(*r) {
                        Obj::Object(_, fields) => fields.iter().any(|(n, _)| *n == id),
                        _ => self.method_of(self.kind(&v), id).is_some(),
                    },
                    _ => self.method_of(self.kind(&v), id).is_some(),
                };
                if f == HasAttr {
                    return Ok(V::Bool(has));
                }
                match (has, args.pos.len() > 2) {
                    (true, _) => self.attr(&a, id),
                    (false, true) => Ok(c),
                    _ => self.attr(&a, id),
                }
            }
            SetAttr => Err(Stop::Unsupported("setattr".into())),
            Callable => {
                let v = self.look(&a)?;
                Ok(V::Bool(match &v {
                    V::Lib(_) => true,
                    V::Sym(id) => self.exists(*id, 0xca11),
                    V::Ref(id) => matches!(self.obj(*id), Obj::Closure(_) | Obj::Bound(..) | Obj::Partial(..)),
                    _ => false,
                }))
            }
            Same => Ok(V::Bool(self.is(&a, &b)?)),
            Identity => Ok(a),
            Hash => self.pure("hash", args, site),
            IsNull => Ok(V::Bool(matches!(self.binary(Op::Eq, &a, &V::Null)?, V::Bool(true)))),
            NotNull => Ok(V::Bool(matches!(self.binary(Op::Eq, &a, &V::Null)?, V::Bool(false)))),
            OrElse => if matches!(self.binary(Op::Eq, &a, &V::Null)?, V::Bool(true)) { Ok(b) } else { Ok(a) },
            NewErr => {
                let ty = if self.r.lang == Lang::Rust { "Err" } else { "error" };
                self.alloc(Obj::Exc(ty.into(), args.pos))
            }
            IntDivF => {
                let (x, y) = (self.integer(&a)?, self.integer(&b)?);
                if y == 0 {
                    return self.fail(Fail::Zero);
                }
                self.int(x.checked_div(y))
            }
            KSort => {
                let (id, items) = self.map_items(&a)?;
                let items = self.sorted_pairs(items)?;
                *self.touch(id) = Obj::Map(items, None);
                Ok(V::Bool(true))
            }
            StrPos => Ok(match self.position_of(&args, false)? {
                -1 => V::Bool(false),
                i => V::Int(i),
            }),
            InArray => self.contains(&b, &a).map(V::Bool),
            HasRev => self.lib(Has, Args::of(vec![b, a]), site),
            Forever => loop {
                self.call(&a, Args::default())?;
            },
            Downto | Upto => {
                let (from, to) = (self.integer(&a)?, self.integer(&b)?);
                let n = if f == Upto { to - from } else { from - to } + 1;
                for i in 0..n.clamp(0, ITEMS as i128) {
                    self.call(&c, Args::of(vec![V::Int(if f == Upto { from + i } else { from - i })]))?;
                }
                Ok(a)
            }
            MethodCaller => Ok(V::Null),
            Unwrap => if self.look(&a)?.is_null() { self.fail(Fail::Null) } else { Ok(a) },
            Partial => {
                let rest = args.pos.split_off(1);
                self.alloc(Obj::Partial(a, rest, args.named))
            }
            ItemGetter | AttrGetter => self.alloc(Obj::Partial(V::Lib(f), args.pos, vec![])),
            Cast => Ok(b),

            // numbers
            Abs => {
                let v = self.need(&a, kind::NUM, kind::INT)?;
                match v {
                    V::Int(i) => self.int(i.checked_abs()),
                    V::Float(x) => Ok(V::Float(x.abs())),
                    V::Bool(b) => Ok(V::Int(b as i128)),
                    V::Ref(_) => {
                        let neg = matches!(self.order(&v, &V::Int(0))?, Some(Ordering::Less));
                        if neg { self.binary(Op::Mul, &v, &V::Int(-1)) } else { Ok(v) }
                    }
                    _ => self.fail(Fail::Type),
                }
            }
            Round if args.pos.len() > 1 => match self.need(&a, kind::NUM, kind::FLOAT)? {
                V::Int(i) if matches!(self.look(&b)?, V::Int(0..)) => Ok(V::Int(i)),
                v => self.pure("round", Args::of(vec![v, b]), site),
            },
            Round | Floor | Ceil | Trunc => self.round_to(&a, f),
            Sqrt => {
                let v = self.need(&a, kind::NUM, kind::INT)?;
                match self.number(&v) {
                    Some(x) if x < 0.0 && self.r.lang == Lang::Python => self.fail(Fail::Value),
                    Some(x) => Ok(self.float(x.sqrt())),
                    None => self.fail(Fail::Type),
                }
            }
            DivMod => {
                let q = self.binary(Op::IntDiv, &a, &b)?;
                let r = self.binary(Op::Mod, &a, &b)?;
                self.alloc(Obj::Tuple(vec![q, r]))
            }
            Pow => {
                if args.pos.len() > 2 {
                    return self.pure("pow", args, site);
                }
                self.binary(Op::Pow, &a, &b)
            }
            Chr => match u32::try_from(self.integer(&a)?).ok().and_then(char::from_u32) {
                Some(c) => Ok(V::str(&c.to_string())),
                None => self.fail(Fail::Value),
            },
            Ord | CharCode | CodePoint => {
                let s = self.str(&a)?;
                let i = if f != Ord && args.pos.len() > 1 { self.integer(&b)?.max(0) as usize } else { 0 };
                if f == Ord && self.r.lang == Lang::Python && s.chars().count() != 1 {
                    return self.fail(Fail::Type);
                }
                let all = self.letters(&s);
                match all.get(i) {
                    // A pair read from its first half is one character.
                    Some(0xd800..=0xdbff) if f == CodePoint => {
                        let both = self.spelled(all.get(i..i + 2).unwrap_or(&all[i..]))?;
                        Ok(both.chars().next().map_or(V::Undef, |c| V::Int(c as i128)))
                    }
                    None if f == CodePoint => Ok(V::Undef),
                    Some(c) => Ok(V::Int(i128::from(*c))),
                    None if f == CharCode => Ok(V::Float(f64::NAN)),
                    None => self.fail(Fail::Type),
                }
            }
            Times => {
                let n = self.integer(&a)?.clamp(0, ITEMS as i128);
                for i in 0..n {
                    self.call(&b, Args::of(vec![V::Int(i)]))?;
                }
                Ok(a)
            }
            Clamp => {
                if self.less(&a, &b)? {
                    return Ok(b);
                }
                if self.less(&c, &a)? { Ok(c) } else { Ok(a) }
            }
            Even | Odd => Ok(V::Bool((self.integer(&a)?.rem_euclid(2) == 0) == (f == Even))),
            Fraction => {
                let one = V::Int(1);
                let v = self.look(&a)?;
                if matches!(v, V::Float(_) | V::Str(_)) {
                    return self.pure("Fraction", args, site);
                }
                self.fraction(&a, if args.pos.len() > 1 { &b } else { &one })
            }
            GcdF => {
                let mut g = 0;
                for v in &args.pos {
                    g = crate::interp::gcd(g, self.integer(v)?);
                }
                Ok(V::Int(g))
            }
            IsNaN => {
                let v = self.need(&a, kind::NUM, kind::INT)?;
                Ok(V::Bool(self.number(&v).is_none_or(f64::is_nan)))
            }
            OpAdd => self.binary(Op::Add, &a, &b),
            OpSub => self.binary(Op::Sub, &a, &b),
            OpMul => self.binary(Op::Mul, &a, &b),
            OpEq => self.binary(Op::Eq, &a, &b),
            OpNe => self.binary(Op::Ne, &a, &b),
            OpLt => self.binary(Op::Lt, &a, &b),
            OpLe => self.binary(Op::Le, &a, &b),
            OpGt => self.binary(Op::Gt, &a, &b),
            OpGe => self.binary(Op::Ge, &a, &b),
            OpNot => Ok(V::Bool(!self.truthy(&a)?)),

            // strings
            Upper | Lower | SwapCase | Title | Capitalize => {
                let s = self.str(&a)?;
                let out: String = match f {
                    Upper => s.to_uppercase(),
                    Lower => s.to_lowercase(),
                    SwapCase => s.chars().flat_map(|c| if c.is_uppercase() { c.to_lowercase().collect::<Vec<_>>() } else { c.to_uppercase().collect() }).collect(),
                    _ => {
                        let mut start = true;
                        s.chars()
                            .flat_map(|c| {
                                let up = start;
                                start = f == Title && !c.is_alphabetic();
                                if up { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }
                            })
                            .collect()
                    }
                };
                self.string(out)
            }
            Strip | LStrip | RStrip => {
                let s = self.str(&a)?;
                let set = self.stripper(&args)?;
                let cut = |c: char| set.as_ref().map_or(c.is_whitespace(), |s| s.contains(&c));
                Ok(V::str(match f {
                    LStrip => s.trim_start_matches(cut),
                    RStrip => s.trim_end_matches(cut),
                    _ => s.trim_matches(cut),
                }))
            }
            Split => self.split(&args),
            SplitRev => self.split(&Args::of(vec![b, a])),
            RSplit => {
                let s = self.str(&a)?;
                if b.is_null() || args.pos.len() < 3 && args.named.is_empty() {
                    return if args.pos.len() < 3 { self.split(&args) } else { Err(Stop::Unsupported("rsplit".into())) };
                }
                let sep = self.str(&b)?;
                let n = match args.pos.get(2).cloned().or_else(|| self.named(&args, "maxsplit")) {
                    Some(v) => self.integer(&v)?.max(0) as usize,
                    None => usize::MAX - 1,
                };
                if sep.is_empty() {
                    return self.fail(Fail::Value);
                }
                let mut parts: Vec<String> = s.rsplitn(n + 1, &*sep).map(str::to_owned).collect();
                parts.reverse();
                self.strings(parts)
            }
            SplitLines => {
                let s = self.str(&a)?;
                let keep = args.pos.len() > 1 && self.truthy(&b)? || self.named(&args, "keepends").is_some();
                let mut out = Vec::new();
                let mut rest = &*s;
                while !rest.is_empty() {
                    let end = rest.find(['\n', '\r', '\x0b', '\x0c']).unwrap_or(rest.len());
                    let width = if rest[end..].starts_with("\r\n") { 2 } else { usize::from(end < rest.len()) };
                    out.push(rest[..if keep { end + width } else { end }].to_owned());
                    rest = &rest[end + width..];
                }
                self.strings(out)
            }
            Join => self.join(&a, &b),
            JoinRev => {
                let sep = if args.pos.len() > 1 { b } else { V::str(",") };
                self.join(&sep, &a)
            }
            StartsWith | EndsWith => self.affix(&args, f == EndsWith),
            Find | RFind => {
                let i = self.position_of(&args, f == RFind)?;
                Ok(if i < 0 && matches!(self.r.lang, Lang::Ruby | Lang::Rust) { V::Null } else { V::Int(i) })
            }
            StrIndex => match self.position_of(&args, false)? {
                -1 => self.fail(Fail::Value),
                i => Ok(V::Int(i)),
            },
            Replace | ReplaceFirst => {
                let s = self.str(&a)?;
                let from = self.look(&b)?;
                let V::Str(from) = from else { return self.pure("replace", args, site) };
                let V::Str(to) = self.look(&c)? else { return self.pure("replace", args, site) };
                let n = match (f, args.pos.get(3)) {
                    (ReplaceFirst, _) => 1,
                    (_, Some(v)) => usize::try_from(self.integer(v)?).unwrap_or(usize::MAX),
                    _ => usize::MAX,
                };
                self.memory(((s.len() + 1) * to.len()) as u64 / 4)?;
                self.string(if n == usize::MAX { s.replace(&*from, &to) } else { s.replacen(&*from, &to, n) })
            }
            Repeat => self.binary(Op::Mul, &a, &b),
            Format => self.format(args),
            Printf => {
                let f = self.str(&a)?;
                let rest = self.alloc(Obj::Tuple(args.pos.split_off(1)))?;
                self.printf(&f, &rest)
            }
            IsDigit | IsAlpha | IsAlnum | IsSpace | IsUpper | IsLower | IsIdent => {
                let s = self.str(&a)?;
                let all = |t: fn(char) -> bool| !s.is_empty() && s.chars().all(t);
                Ok(V::Bool(match f {
                    IsDigit => all(char::is_numeric),
                    IsAlpha => all(char::is_alphabetic),
                    IsAlnum => all(char::is_alphanumeric),
                    IsSpace => all(char::is_whitespace),
                    IsUpper => s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase),
                    IsLower => s.chars().any(char::is_lowercase) && !s.chars().any(char::is_uppercase),
                    _ => all(|c| c.is_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_numeric()),
                }))
            }
            CharAt => {
                let i = if args.pos.len() > 1 { b } else { V::Int(0) };
                let s = self.str(&a)?;
                let i = self.integer(&i)?;
                let all = self.letters(&s);
                let one = usize::try_from(i).ok().and_then(|i| all.get(i..=i)).unwrap_or(&[]);
                Ok(V::Str(self.spelled(one)?.into()))
            }
            Substring | SubstrLen => {
                let s = self.str(&a)?;
                let s = self.letters(&s);
                let at = |m: &mut Self, v: &V, d: usize| -> Res<usize> {
                    Ok(if m.look(v)?.is_null() { d } else { m.integer(v)?.clamp(0, s.len() as i128) as usize })
                };
                let (mut lo, mut hi) = (at(self, &b, 0)?, at(self, &c, s.len())?);
                if f == SubstrLen {
                    if self.r.lang == Lang::CSharp && !c.is_null() && lo + hi > s.len() {
                        return self.fail(Fail::Index);
                    }
                    hi = (lo + if c.is_null() { s.len() } else { hi }).min(s.len());
                } else if lo > hi {
                    (lo, hi) = (hi, lo);
                }
                let part = self.spelled(&s[lo.min(hi)..hi])?;
                self.string(part)
            }
            PadStart | PadEnd | Center | ZFill => {
                let s = self.str(&a)?;
                let width = self.integer(&b)?.clamp(0, 10_000) as usize;
                let fill = if args.pos.len() > 2 { self.str(&c)? } else { if f == ZFill { "0" } else { " " }.into() };
                self.no_pair(&fill)?;
                let gap = width.saturating_sub(self.letters(&s).len());
                if fill.is_empty() {
                    return Ok(V::Str(s));
                }
                let pad = |n: usize| fill.chars().cycle().take(n).collect::<String>();
                self.string(match f {
                    PadStart => pad(gap) + &s,
                    PadEnd => s.to_string() + &pad(gap),
                    ZFill if s.starts_with(['-', '+']) => format!("{}{}{}", &s[..1], pad(gap), &s[1..]),
                    ZFill => pad(gap) + &s,
                    _ => {
                        // CPython puts the odd space on the left when the width is odd.
                        let left = gap / 2 + (gap & width & 1);
                        pad(left) + &s + &pad(gap - left)
                    }
                })
            }
            Partition | RPartition => {
                let (s, sep) = (self.str(&a)?, self.str(&b)?);
                if sep.is_empty() {
                    return self.fail(Fail::Value);
                }
                let at = if f == Partition { s.find(&*sep) } else { s.rfind(&*sep) };
                if let V::Sym(id) = &a {
                    self.world.want(*id, &V::Str(format!("a{sep}b").into()));
                }
                let parts = match at {
                    Some(i) => [&s[..i], &*sep, &s[i + sep.len()..]],
                    None if f == Partition => [&*s, "", ""],
                    None => ["", "", &*s],
                };
                self.alloc(Obj::Tuple(parts.iter().map(|p| V::str(p)).collect()))
            }
            RemovePrefix | RemoveSuffix => {
                let (s, t) = (self.str(&a)?, self.str(&b)?);
                let cut = if f == RemovePrefix { s.strip_prefix(&*t) } else { s.strip_suffix(&*t) };
                Ok(V::str(cut.unwrap_or(&s)))
            }
            Encode => {
                let s = self.str(&a)?;
                Ok(V::Bytes(s.as_bytes().into()))
            }
            QueryEscape | PathEscape => {
                let s = self.str(&a)?;
                // Go `net/url`: a space is `+` in a query, `%20` in a path
                // segment; `$&+:=@` stay in a path segment, `,` and `?` do not.
                let kept = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
                let mut out = String::new();
                for b in s.bytes() {
                    if f == QueryEscape && b == b' ' {
                        out.push('+');
                    } else if kept(b) || f == PathEscape && matches!(b, b'$' | b'&' | b'+' | b':' | b'=' | b'@') {
                        out.push(b as char);
                    } else {
                        out.push_str(&format!("%{b:02X}"));
                    }
                }
                self.string(out)
            }
            Chars => {
                let it = self.iter(&a)?;
                self.lazy(crate::value::Iter::Chain(VecDeque::from([it])))
            }

            // lists
            Push => {
                let known = self.look(&a)?;
                if self.kind(&known) == kind::SET {
                    return self.lib(Add, args, site);
                }
                let (id, mut items) = self.own_list(&a)?;
                items.extend(args.pos.drain(1..));
                let n = items.len();
                self.keep(id, items)?;
                Ok(match self.r.lang {
                    Lang::JavaScript | Lang::TypeScript => V::Int(n as i128),
                    Lang::Ruby => a,
                    _ => V::Null,
                })
            }
            PushNew => {
                let mut items = if self.look(&a)?.is_null() { vec![] } else { self.drain(&a)? };
                items.extend(args.pos.drain(1..));
                self.list(items)
            }
            PushFront => {
                let (id, items) = self.own_list(&a)?;
                let mut all = args.pos.split_off(1);
                all.extend(items);
                self.keep(id, all)?;
                null
            }
            Extend => {
                let (id, mut items) = self.own_list(&a)?;
                items.extend(self.drain(&b)?);
                self.memory(items.len() as u64 * 16)?;
                self.keep(id, items)?;
                null
            }
            Insert => {
                let (id, mut items) = self.own_list(&a)?;
                let n = items.len() as i128;
                let i = self.integer(&b)?;
                items.insert(if i < 0 { (i + n).max(0) } else { i.min(n) } as usize, c);
                self.keep(id, items)?;
                null
            }
            Pop | PopFront | RemoveAt => {
                let k = self.look(&a)?;
                match self.kind(&k) {
                    kind::MAP => return self.lib(if f == Pop { PopKey } else { Delete }, args, site),
                    kind::SET => return self.lib(PopItem, args, site),
                    _ => {}
                }
                let (id, mut items) = self.own_list(&a)?;
                let i = if args.pos.len() > 1 { self.integer(&b)? } else { -((f == Pop) as i128) };
                let i = if i < 0 { i + items.len() as i128 } else { i };
                if i < 0 || i >= items.len() as i128 {
                    return if matches!(self.r.lang, Lang::Python | Lang::CSharp) { self.fail(Fail::Index) } else { null };
                }
                let v = items.remove(i as usize);
                self.keep(id, items)?;
                Ok(v)
            }
            Remove => {
                let k = self.look(&a)?;
                let V::Ref(id) = k else { return self.fail(Fail::Type) };
                let (Obj::List(items) | Obj::Set(items)) = self.obj(id).clone() else { return self.fail(Fail::Type) };
                let mut items = items;
                match self.member(&items, &b)? {
                    Some(i) => {
                        items.remove(i);
                        self.keep(id, items)?;
                        null
                    }
                    None => self.fail(if self.kind(&k) == kind::SET { Fail::Key } else { Fail::Value }),
                }
            }
            Clear => {
                let k = self.need(&a, kind::LIST | kind::MAP | kind::SET, kind::LIST)?;
                let V::Ref(id) = k else { return self.fail(Fail::Type) };
                match self.touch(id) {
                    Obj::List(v) | Obj::Set(v) => v.clear(),
                    Obj::Map(v, _) => v.clear(),
                    _ => return self.fail(Fail::Type),
                }
                null
            }
            Index | IndexOf => {
                let known = self.look(&b)?;
                if f == IndexOf && matches!(&known, V::Ref(id) if matches!(self.obj(*id), Obj::Closure(_))) {
                    return self.lib(FindIndexWhere, args, site);
                }
                let items = self.drain(&a)?;
                match (self.member(&items, &b)?, f) {
                    (Some(i), _) => Ok(V::Int(i as i128)),
                    (None, Index) => self.fail(Fail::Value),
                    _ => Ok(if self.r.lang == Lang::Ruby { V::Null } else { V::Int(-1) }),
                }
            }
            Count => {
                let k = self.look(&a)?;
                if let V::Str(s) = k {
                    let t = self.str(&b)?;
                    let n = if t.is_empty() { s.chars().count() + 1 } else { s.matches(&*t).count() };
                    return Ok(V::Int(n as i128));
                }
                let items = self.drain(&a)?;
                if args.pos.len() < 2 {
                    return Ok(V::Int(items.len() as i128));
                }
                let mut n = 0;
                for v in &items {
                    n += if self.r.lang == Lang::Python { self.eq(v, &b)? } else {
                        let t = self.call(&b, Args::of(vec![v.clone()]))?;
                        self.truthy(&t)?
                    } as i128;
                }
                Ok(V::Int(n))
            }
            Sort | Sorted | SortBy => {
                let key = self.named(&args, "key");
                let reverse = match self.named(&args, "reverse") {
                    Some(v) => self.truthy(&v)?,
                    None => false,
                };
                let items = if f == Sort { self.own_list(&a)?.1 } else { self.drain(&a)? };
                let js = matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript);
                let by = args.pos.len() > 1 && f != SortBy;
                let items = if by {
                    self.sorted_by(items, &b)?
                } else if js {
                    // Without a comparison JavaScript sorts by text.
                    let mut keyed = Vec::new();
                    for v in items {
                        keyed.push((self.text(&v)?, v));
                    }
                    keyed.sort_by(|a, b| a.0.cmp(&b.0));
                    keyed.into_iter().map(|(_, v)| v).collect()
                } else {
                    let key = if f == SortBy { Some(b) } else { key };
                    self.sorted(items, key, reverse)?
                };
                // Sorted, the order is no longer the set's.
                self.run.unordered.set(false);
                if f == Sort || f == SortBy && self.r.lang == Lang::Rust {
                    let (id, _) = self.own_list(&a)?;
                    self.keep(id, items)?;
                    return if js { Ok(a) } else { null };
                }
                self.list(items)
            }
            Reverse => {
                let (id, mut items) = self.own_list(&a)?;
                items.reverse();
                self.keep(id, items)?;
                Ok(if matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript) { a } else { V::Null })
            }
            Reversed => {
                if let V::Str(s) = self.look(&a)? {
                    if self.r.lang != Lang::Python {
                        return self.string(s.chars().rev().collect());
                    }
                }
                let mut items = self.drain(&a)?;
                items.reverse();
                self.lazy(crate::value::Iter::Buf(items.into(), false))
            }
            First | Last => {
                let items = self.drain(&a)?;
                if args.pos.len() > 1 {
                    let n = self.integer(&b)?.clamp(0, items.len() as i128) as usize;
                    return self.list(if f == First { items[..n].to_vec() } else { items[items.len() - n..].to_vec() });
                }
                Ok((if f == First { items.first() } else { items.last() }).cloned().unwrap_or(V::Null))
            }
            Map | FlatMap => {
                if self.r.lang == Lang::Rust && f == Map {
                    let known = self.look(&a)?;
                    if known.is_null() {
                        return null;
                    }
                    let it = self.iter(&a)?;
                    return self.iterator(crate::value::Iter::Map(b, vec![it]));
                }
                let mut out = Vec::new();
                for (i, v) in self.drain(&a)?.into_iter().enumerate() {
                    let v = self.visit(&b, v, i)?;
                    if f == FlatMap && self.kind_at(&v)? & (kind::LIST | kind::TUPLE | crate::library::ITER) != 0 {
                        out.extend(self.drain(&v)?);
                    } else {
                        out.push(v);
                    }
                }
                self.list(out)
            }
            MapRev => {
                let mut its = Vec::new();
                for v in &args.pos[1..] {
                    its.push(self.iter(v)?);
                }
                self.lazy(crate::value::Iter::Map(a, its))
            }
            Filter => {
                let mut out = Vec::new();
                for (i, v) in self.drain(&a)?.into_iter().enumerate() {
                    let t = self.visit(&b, v.clone(), i)?;
                    if self.truthy(&t)? {
                        out.push(v);
                    }
                }
                if self.r.lang == Lang::Rust {
                    return self.iterator(crate::value::Iter::Buf(out.into(), false));
                }
                self.list(out)
            }
            Reject => {
                let it = self.iter(&a)?;
                self.lazy(crate::value::Iter::Filter(b, it, false))
            }
            FilterRev => {
                let it = self.iter(&b)?;
                self.lazy(crate::value::Iter::Filter(a, it, true))
            }
            Each => {
                let k = self.look(&a)?;
                if self.kind(&k) == kind::MAP {
                    let js = matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript);
                    for (k, v) in self.map_items(&k)?.1 {
                        self.call(&b, Args::of(if js { vec![v, k] } else { vec![k, v] }))?;
                    }
                    return Ok(a);
                }
                for (i, v) in self.drain(&a)?.into_iter().enumerate() {
                    self.visit(&b, v, i)?;
                }
                Ok(if self.r.lang == Lang::Ruby { a } else { V::Null })
            }
            Reduce | ReduceRev | FoldInit => {
                let (list, fun, init) = match f {
                    ReduceRev => (b, a, args.pos.get(2).cloned()),
                    FoldInit => (a, c, Some(b)),
                    _ if self.r.lang == Lang::Ruby && args.pos.len() > 2 => (a, c, Some(b)),
                    _ => (a, b, args.pos.get(2).cloned()),
                };
                let mut items = self.drain(&list)?.into_iter();
                let mut acc = match init.or_else(|| items.next()) {
                    Some(v) => v,
                    None => return self.fail(Fail::Type),
                };
                for v in items {
                    acc = self.call(&fun, Args::of(vec![acc, v]))?;
                }
                Ok(acc)
            }
            Any | All | NoneOf => {
                let it = self.iter(&a)?;
                while let Some(v) = self.step(&it)? {
                    let t = if args.pos.len() > 1 { self.call(&b, Args::of(vec![v]))? } else { v };
                    if self.truthy(&t)? != (f == All) {
                        return Ok(V::Bool(f == Any));
                    }
                }
                Ok(V::Bool(f != Any))
            }
            FindWhere | FindIndexWhere => {
                for (i, v) in self.drain(&a)?.into_iter().enumerate() {
                    let t = self.visit(&b, v.clone(), i)?;
                    if self.truthy(&t)? {
                        return Ok(if f == FindWhere { v } else { V::Int(i as i128) });
                    }
                }
                Ok(match (f, self.r.lang) {
                    (FindWhere, Lang::JavaScript | Lang::TypeScript) => V::Undef,
                    (FindWhere, _) | (_, Lang::Rust | Lang::Ruby) => V::Null,
                    _ => V::Int(-1),
                })
            }
            Concat => {
                if let V::Str(_) = self.look(&a)? {
                    let mut s = String::new();
                    for v in &args.pos {
                        s += &self.text(v)?;
                    }
                    return self.string(s);
                }
                let mut out = self.drain(&a)?;
                for v in &args.pos[1..] {
                    let c = self.look(v)?;
                    if self.kind(&c) & (kind::LIST | kind::TUPLE) != 0 {
                        out.extend(self.drain(&c)?);
                    } else {
                        out.push(v.clone());
                    }
                }
                self.list(out)
            }
            Sum => {
                let mut acc = args.pos.get(1).cloned().or_else(|| self.named(&args, "start")).unwrap_or(V::Int(0));
                let it = self.iter(&a)?;
                while let Some(v) = self.step(&it)? {
                    acc = self.binary(Op::Add, &acc, &v)?;
                }
                Ok(acc)
            }
            Min => self.best(args, Ordering::Less),
            Max => self.best(args, Ordering::Greater),
            MinBy | MaxBy => {
                let key = self.names.id("key");
                let by = Args { pos: vec![a], named: vec![(key, b)] };
                self.best(by, if f == MinBy { Ordering::Less } else { Ordering::Greater })
            }
            Uniq => {
                let items = self.drain(&a)?;
                let items = self.distinct(items)?;
                self.list(items)
            }
            Zip => {
                if let Some(v) = self.named(&args, "strict") {
                    if self.truthy(&v)? {
                        return Err(Stop::Unsupported("zip strict".into()));
                    }
                }
                let mut its = Vec::new();
                for v in &args.pos {
                    its.push(self.iter(v)?);
                }
                self.lazy(crate::value::Iter::Zip(its))
            }
            ZipLongest => {
                let fill = self.named(&args, "fillvalue").unwrap_or(V::Null);
                let mut rows = Vec::new();
                for v in &args.pos {
                    rows.push(self.drain(v)?);
                }
                let n = rows.iter().map(Vec::len).max().unwrap_or(0);
                let mut out = VecDeque::new();
                for i in 0..n {
                    let row = rows.iter().map(|r| r.get(i).cloned().unwrap_or_else(|| fill.clone())).collect();
                    out.push_back(self.alloc(Obj::Tuple(row))?);
                }
                self.iterator(crate::value::Iter::Buf(out, false))
            }
            Take | Drop => {
                let n = self.integer(&b)?.max(0) as usize;
                let it = self.iter(&a)?;
                if f == Take {
                    return self.lazy(crate::value::Iter::Take(n, it));
                }
                for _ in 0..n.min(ITEMS) {
                    if self.step(&it)?.is_none() {
                        break;
                    }
                }
                self.lazy(crate::value::Iter::Chain(VecDeque::from([it])))
            }
            Compact => {
                let mut out = Vec::new();
                for v in self.drain(&a)? {
                    if !self.look(&v)?.is_null() {
                        out.push(v);
                    }
                }
                self.list(out)
            }
            Flatten => {
                let mut out = Vec::new();
                for v in self.drain(&a)? {
                    if self.kind_at(&v)? & (kind::LIST | kind::TUPLE) != 0 {
                        out.extend(self.drain(&v)?);
                    } else {
                        out.push(v);
                    }
                }
                self.list(out)
            }
            SliceOf => {
                if self.r.lang == Lang::Ruby {
                    return Err(Stop::Unsupported("slice".into()));
                }
                self.slice(&a, &b, &c, &V::Null)
            }
            Enumerate => {
                let start = args.pos.get(1).cloned().or_else(|| self.named(&args, "start"));
                let start = match &start {
                    Some(v) if self.r.lang == Lang::Python => self.integer(v)?,
                    _ => 0,
                };
                let it = self.iter(&a)?;
                let it = self.lazy(crate::value::Iter::Enumerate(start, it))?;
                if self.r.lang == Lang::Ruby && args.pos.len() > 1 {
                    for pair in self.drain(&it)? {
                        self.call(&b, Args::of(vec![pair]))?;
                    }
                }
                Ok(it)
            }
            F::Range => {
                let mut n = Vec::new();
                for v in &args.pos {
                    n.push(self.integer(v)?);
                }
                let (lo, hi, by) = match n[..] {
                    [hi] => (0, hi, 1),
                    [lo, hi] => (lo, hi, 1),
                    [lo, hi, by] if by != 0 => (lo, hi, by),
                    _ => return self.fail(Fail::Value),
                };
                self.alloc(Obj::Range(lo, hi, by))
            }
            Iter => {
                if args.pos.len() > 1 {
                    return Err(Stop::Unsupported("iter with a sentinel".into()));
                }
                self.iter(&a)
            }
            Next => {
                let it = self.look(&a)?;
                if let V::Sym(id) = it {
                    // An iterator nobody knows: another answer each time.
                    let next = self.names.id("__next__");
                    let callee = self.path(P::Attr(id, next, 0));
                    return self.ask(callee, Args::default(), true, site);
                }
                let known = matches!(&it, V::Ref(id) if matches!(self.obj(*id), Obj::Iter(_)));
                if !known {
                    return self.fail(Fail::Type);
                }
                match self.step(&it)? {
                    Some(v) => Ok(v),
                    None if args.pos.len() > 1 => Ok(b),
                    None if self.r.lang == Lang::Rust => null,
                    None => self.fail(Fail::StopIter),
                }
            }
            Chain => self.iterator(crate::value::Iter::Chain(args.pos.into())),
            ChainOf => {
                let items = self.drain(&a)?;
                self.iterator(crate::value::Iter::Chain(items.into()))
            }
            Cnt => {
                let start = args.pos.first().cloned().or_else(|| self.named(&args, "start"));
                let step = args.pos.get(1).cloned().or_else(|| self.named(&args, "step"));
                let start = match start {
                    Some(v) => self.integer(&v)?,
                    None => 0,
                };
                let step = match step {
                    Some(v) => self.integer(&v)?,
                    None => 1,
                };
                self.iterator(crate::value::Iter::Count(start, step))
            }
            ISlice => {
                let it = self.iter(&a)?;
                let mut n = Vec::new();
                for v in &args.pos[1..] {
                    n.push(if self.look(v)?.is_null() { ITEMS as i128 } else { self.integer(v)? });
                }
                let (lo, hi, by) = match n[..] {
                    [hi] => (0, hi, 1),
                    [lo, hi] => (if self.look(&b)?.is_null() { 0 } else { lo }, hi, 1),
                    [lo, hi, by] => (if self.look(&b)?.is_null() { 0 } else { lo }, hi, by),
                    _ => return self.fail(Fail::Type),
                };
                if lo < 0 || hi < 0 || by < 1 {
                    return self.fail(Fail::Value);
                }
                let mut out = VecDeque::new();
                for i in 0..hi.min(ITEMS as i128) {
                    let Some(v) = self.step(&it)? else { break };
                    if i >= lo && (i - lo) % by == 0 {
                        out.push_back(v);
                    }
                }
                self.iterator(crate::value::Iter::Buf(out, false))
            }
            TakeWhile | DropWhile => {
                let (fun, list) = if self.r.lang == Lang::Python { (a, b) } else { (b, a) };
                let it = self.iter(&list)?;
                self.lazy(if f == TakeWhile { crate::value::Iter::TakeWhile(fun, it, true) } else { crate::value::Iter::DropWhile(fun, it, true) })
            }
            Accumulate => {
                let mut out = VecDeque::new();
                let mut acc: Option<V> = self.named(&args, "initial");
                out.extend(acc.clone());
                for v in self.drain(&a)? {
                    let next = match acc {
                        None => v,
                        Some(x) if args.pos.len() > 1 => self.call(&b, Args::of(vec![x, v]))?,
                        Some(x) => self.binary(Op::Add, &x, &v)?,
                    };
                    out.push_back(next.clone());
                    acc = Some(next);
                }
                self.iterator(crate::value::Iter::Buf(out, false))
            }
            GroupBy | GroupByMap => {
                let key = args.pos.get(1).cloned().or_else(|| self.named(&args, "key"));
                let mut groups: Vec<(V, Vec<V>)> = Vec::new();
                for v in self.drain(&a)? {
                    let k = match &key {
                        Some(f) => self.call(f, Args::of(vec![v.clone()]))?,
                        None => v.clone(),
                    };
                    let mut at = None;
                    // Python groups neighbours only.
                    let from = if f == GroupBy { groups.len().saturating_sub(1) } else { 0 };
                    for i in from..groups.len() {
                        let known = groups[i].0.clone();
                        if self.eq(&known, &k)? {
                            at = Some(i);
                            break;
                        }
                    }
                    match at {
                        Some(i) => groups[i].1.push(v),
                        None => groups.push((k, vec![v])),
                    }
                }
                let mut out = Vec::new();
                for (k, v) in groups {
                    let v = if f == GroupBy { self.iterator(crate::value::Iter::Buf(v.into(), false))? } else { self.list(v)? };
                    out.push((k, v));
                }
                if f == GroupByMap {
                    return self.alloc(Obj::Map(out, None));
                }
                let mut pairs = VecDeque::new();
                for (k, v) in out {
                    pairs.push_back(self.alloc(Obj::Tuple(vec![k, v]))?);
                }
                self.iterator(crate::value::Iter::Buf(pairs, false))
            }
            RepeatV => {
                if args.pos.len() > 1 {
                    let n = self.integer(&b)?.clamp(0, ITEMS as i128) as usize;
                    return self.iterator(crate::value::Iter::Buf(vec![a; n].into(), false));
                }
                self.iterator(crate::value::Iter::Repeat(a))
            }
            Cycle => {
                let items = self.drain(&a)?;
                self.iterator(crate::value::Iter::Cycle(items, 0))
            }
            Pairwise => {
                let items = self.drain(&a)?;
                let mut out = VecDeque::new();
                for w in items.windows(2) {
                    out.push_back(self.alloc(Obj::Tuple(w.to_vec()))?);
                }
                self.iterator(crate::value::Iter::Buf(out, false))
            }
            Product => {
                let mut rows: Vec<Vec<V>> = vec![vec![]];
                for v in &args.pos {
                    let items = self.drain(v)?;
                    if rows.len() * items.len() > ITEMS {
                        return Err(Stop::Limit("length of a sequence"));
                    }
                    rows = rows.iter().flat_map(|r| items.iter().map(move |i| [&r[..], std::slice::from_ref(i)].concat())).collect();
                }
                let mut out = VecDeque::new();
                for r in rows {
                    out.push_back(self.alloc(Obj::Tuple(r))?);
                }
                self.iterator(crate::value::Iter::Buf(out, false))
            }
            Fill => {
                let (id, items) = self.own_list(&a)?;
                self.keep(id, vec![b; items.len()])?;
                Ok(a)
            }

            // maps and sets
            Get | SetDefault => {
                let known = self.look(&a)?;
                if let V::Sym(_) = known {
                    return self.pure("get", args, site);
                }
                let (id, items) = self.map_items(&a)?;
                if let V::Sym(p) = &a {
                    let key = self.look(&b)?;
                    self.world.miss(*p, true, &key, &self.names);
                }
                for (k, v) in &items {
                    if self.eq(k, &b)? {
                        return Ok(v.clone());
                    }
                }
                if f == SetDefault {
                    self.put(id, b, c.clone())?;
                    return Ok(c);
                }
                Ok(match (args.pos.len() > 2, self.r.miss_key) {
                    (true, _) => c,
                    (false, crate::rules::Miss::Undefined) => V::Undef,
                    _ => V::Null,
                })
            }
            SetKey => {
                let (id, _) = self.map_items(&a)?;
                self.put(id, b, c)?;
                Ok(a)
            }
            Has => Ok(V::Bool(self.contains(&a, &b)?)),
            HasValue | Keys | Values | Items => {
                let (_, items) = self.map_items(&a)?;
                let mut out = Vec::new();
                for (k, v) in items {
                    out.push(match f {
                        Keys => k,
                        Items => self.alloc(Obj::Tuple(vec![k, v]))?,
                        _ => v,
                    });
                }
                if f == HasValue {
                    return Ok(V::Bool(self.member(&out, &b)?.is_some()));
                }
                self.list(out)
            }
            Delete | PopKey => {
                let (id, items) = self.map_items(&a)?;
                if let V::Sym(p) = &a {
                    let key = self.look(&b)?;
                    self.world.miss(*p, true, &key, &self.names);
                }
                for (i, (k, v)) in items.iter().enumerate() {
                    if self.eq(k, &b)? {
                        if let Obj::Map(items, _) = self.touch(id) {
                            items.remove(i);
                        }
                        return Ok(if f == PopKey { v.clone() } else { V::Bool(true) });
                    }
                }
                match f {
                    PopKey if args.pos.len() > 2 => Ok(c),
                    PopKey if self.r.lang == Lang::Python => self.fail(Fail::Key),
                    PopKey => null,
                    _ => Ok(V::Bool(false)),
                }
            }
            PopItem => {
                let k = self.look(&a)?;
                let V::Ref(id) = k else { return self.fail(Fail::Type) };
                let popped = match self.touch(id) {
                    Obj::Map(items, _) => items.pop().map(|(k, v)| vec![k, v]),
                    Obj::Set(items) => items.pop().map(|v| vec![v]),
                    _ => return self.fail(Fail::Type),
                };
                match popped {
                    Some(mut v) if v.len() == 1 => Ok(v.remove(0)),
                    Some(v) => self.alloc(Obj::Tuple(v)),
                    None => self.fail(Fail::Key),
                }
            }
            Update => {
                let k = self.need(&a, kind::MAP | kind::SET, kind::MAP)?;
                let V::Ref(id) = k else { return self.fail(Fail::Type) };
                if let Obj::Set(items) = self.obj(id).clone() {
                    let mut all = items;
                    for v in &args.pos[1..] {
                        all.extend(self.drain(v)?);
                    }
                    let all = self.distinct(all)?;
                    self.keep(id, all)?;
                    return null;
                }
                self.put_all(id, &b)?;
                for (n, v) in std::mem::take(&mut args.named) {
                    let k = V::Str(self.names.text(n));
                    self.put(id, k, v)?;
                }
                null
            }
            Merge => {
                let copy = self.lib(TDict, Args::of(vec![a]), site)?;
                if let V::Ref(id) = copy {
                    self.put_all(id, &b)?;
                }
                Ok(copy)
            }
            FromKeys => {
                let map = self.alloc(Obj::Map(vec![], None))?;
                if let V::Ref(id) = map {
                    for k in self.drain(&a)? {
                        self.put(id, k, b.clone())?;
                    }
                }
                Ok(map)
            }
            Counter => {
                let zero = V::Lib(TInt);
                let map = self.alloc(Obj::Map(vec![], Some(zero)))?;
                if let (V::Ref(_), false) = (&map, args.pos.is_empty()) {
                    for k in self.drain(&a)? {
                        let n = self.index(&map, &k)?;
                        let n = self.binary(Op::Add, &n, &V::Int(1))?;
                        if let V::Ref(id) = map {
                            self.put(id, k, n)?;
                        }
                    }
                }
                Ok(map)
            }
            DefaultDict => {
                let map = self.alloc(Obj::Map(vec![], Some(a).filter(|a| !a.is_null())))?;
                if let (V::Ref(id), true) = (&map, args.pos.len() > 1) {
                    self.put_all(*id, &b)?;
                }
                Ok(map)
            }
            MostCommon => {
                let pairs = self.lib(Items, Args::of(vec![a]), site)?;
                let pairs = self.drain(&pairs)?;
                let second = self.alloc(Obj::Partial(V::Lib(ItemGetter), vec![V::Int(1)], vec![]))?;
                let mut pairs = self.sorted(pairs, Some(second), true)?;
                if args.pos.len() > 1 && !self.look(&b)?.is_null() {
                    pairs.truncate(self.integer(&b)?.max(0) as usize);
                }
                self.list(pairs)
            }
            Add | Discard => {
                let k = self.need(&a, kind::SET | kind::LIST, kind::SET)?;
                let V::Ref(id) = k else { return self.fail(Fail::Type) };
                let (Obj::Set(items) | Obj::List(items)) = self.obj(id).clone() else { return self.fail(Fail::Type) };
                let mut items = items;
                let at = self.member(&items, &b)?;
                match (f, at) {
                    (Add, None) => items.push(b),
                    (Discard, Some(i)) => {
                        items.remove(i);
                    }
                    _ => return Ok(if self.r.lang == Lang::Python { V::Null } else { V::Bool(false) }),
                }
                self.keep(id, items)?;
                Ok(match self.r.lang {
                    Lang::Python => V::Null,
                    Lang::JavaScript | Lang::TypeScript if f == Add => a,
                    _ => V::Bool(true),
                })
            }
            Union | Intersection | Difference | SymDiff => {
                let mut acc = self.drain(&a)?;
                for other in &args.pos[1..] {
                    let other = self.drain(other)?;
                    let mut next = Vec::new();
                    for v in &acc {
                        let inside = self.member(&other, v)?.is_some();
                        if f == Union || inside == (f == Intersection) {
                            next.push(v.clone());
                        }
                    }
                    if matches!(f, Union | SymDiff) {
                        for v in &other {
                            if self.member(&acc, v)?.is_none() {
                                next.push(v.clone());
                            }
                        }
                    }
                    acc = next;
                }
                let acc = self.distinct(acc)?;
                self.alloc(Obj::Set(acc))
            }
            IsSubset | IsSuperset | IsDisjoint => {
                let (small, big) = if f == IsSuperset { (b, a) } else { (a, b) };
                let big = self.drain(&big)?;
                for v in self.drain(&small)? {
                    if self.member(&big, &v)?.is_some() == (f == IsDisjoint) {
                        return Ok(V::Bool(false));
                    }
                }
                Ok(V::Bool(true))
            }

            // regular expressions
            ReCompile | ReMatch | ReFull | ReSearch | ReFindIter | ReFindAll | ReSub | ReSplit | ReEscape => {
                match self.re(f, &args)? {
                    Some(v) => Ok(v),
                    None => self.pure(&format!("{f:?}"), args, site),
                }
            }
            MGroup if args.pos.len() > 2 => {
                let mut out = Vec::new();
                for which in &args.pos[1..] {
                    let g = self.group(&a, Some(which))?;
                    out.push(self.matched(&a, g)?);
                }
                self.alloc(Obj::Tuple(out))
            }
            MGroup => {
                let g = self.group(&a, args.pos.get(1))?;
                self.matched(&a, g)
            }
            MGroups | MGroupDict => {
                let V::Ref(id) = self.look(&a)? else { return self.fail(Fail::Type) };
                let Obj::Match(_, groups, names) = self.obj(id).clone() else { return self.fail(Fail::Type) };
                let mut out = Vec::new();
                for g in &groups[1..] {
                    out.push(self.matched(&a, *g)?);
                }
                if f == MGroups {
                    return self.alloc(Obj::Tuple(out));
                }
                let items = names.iter().map(|(n, i)| (V::str(n), out[i - 1].clone())).collect();
                self.alloc(Obj::Map(items, None))
            }
            MStart | MEnd | MSpan => {
                let (x, y) = self.group(&a, args.pos.get(1))?.map_or((-1, -1), |(x, y)| (x as i128, y as i128));
                match f {
                    MStart => Ok(V::Int(x)),
                    MEnd => Ok(V::Int(y)),
                    _ => self.alloc(Obj::Tuple(vec![V::Int(x), V::Int(y)])),
                }
            }
            #[allow(unreachable_patterns)]
            f => Err(Stop::Unsupported(format!("operation {f:?}"))),
        }
    }
}
