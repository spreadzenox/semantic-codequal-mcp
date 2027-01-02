//! What Swift calls the common operations, and what it alone does. A method is
//! named with the words of its arguments: `first(where:)` is not `first`.
use super::*;

const SEQ: u16 = kind::LIST | kind::TUPLE | library::ITER;

pub(crate) fn method(on: u16, name: &str) -> Option<F> {
    let list = on & (SEQ | kind::SET | kind::MAP) != 0;
    Some(match name {
        "count" => F::Len,
        "isEmpty" => F::IsEmpty,
        "keys" if on & kind::MAP != 0 => F::Keys,
        "values" if on & kind::MAP != 0 => F::Values,
        "contains" if on & (SEQ | kind::SET | kind::STR) != 0 => F::Contains,
        "union" if on & kind::SET != 0 => F::Union,
        "intersection" if on & kind::SET != 0 => F::Intersection,
        "subtracting" if on & kind::SET != 0 => F::Difference,
        "symmetricDifference" if on & kind::SET != 0 => F::SymDiff,
        "formUnion" if on & kind::SET != 0 => F::Update,
        "append" if on & kind::LIST != 0 => F::Push,
        "sort" if on & kind::LIST != 0 => F::Sort,
        "reverse" if on & kind::LIST != 0 => F::Reverse,
        "removeAll" if list => F::Clear,
        "first" if on & (SEQ | kind::STR) != 0 => F::First,
        "last" if on & (SEQ | kind::STR) != 0 => F::Last,
        "map" if list => F::Map,
        "filter" if on & SEQ != 0 => F::Filter,
        "flatMap" if on & SEQ != 0 => F::FlatMap,
        "forEach" if list => F::Each,
        "allSatisfy" if list => F::All,
        "sorted" if list => F::Sorted,
        "reversed" if on & (SEQ | kind::STR) != 0 => F::Reversed,
        "enumerated" if list => F::Enumerate,
        "min" if list => F::Min,
        "max" if list => F::Max,
        "lazy" if list => F::Identity,
        "reduce" if list => F::FoldInit,
        "lowercased" | "localizedLowercase" if on & kind::STR != 0 => F::Lower,
        "uppercased" | "localizedUppercase" if on & kind::STR != 0 => F::Upper,
        "hasPrefix" if on & kind::STR != 0 => F::StartsWith,
        "hasSuffix" if on & kind::STR != 0 => F::EndsWith,
        "description" if on & (kind::STR | kind::NUM) != 0 => F::TStr,
        "magnitude" if on & kind::NUM != 0 => F::Abs,
        _ => return None,
    })
}

/// Read without a call.
pub(super) fn property(f: F) -> bool {
    matches!(f, F::Len | F::IsEmpty | F::First | F::Last | F::Keys | F::Values | F::Identity | F::TStr | F::Abs)
}

/// What a name says of who has it, when nothing else does.
pub(crate) fn receiver(name: &str) -> u16 {
    match name {
        "enumerated" | "compactMap" | "flatMap" | "forEach" | "sorted" | "sort" | "allSatisfy" | "reduce" | "reduce(into:)" | "first(where:)"
        | "last(where:)" | "firstIndex(where:)" | "firstIndex(of:)" | "contains(where:)" | "sorted(by:)" | "sort(by:)" | "joined(separator:)"
        | "removeAll(where:)" | "min(by:)" | "max(by:)" | "removeLast" | "removeFirst" | "popLast" => kind::LIST,
        "mapValues" | "removeValue(forKey:)" | "updateValue(forKey:)" | "compactMapValues" => kind::MAP,
        "lowercased" | "uppercased" | "hasPrefix" | "hasSuffix" | "trimmingCharacters(in:)" | "components(separatedBy:)"
        | "replacingOccurrences(of:with:)" => kind::STR,
        _ => 0,
    }
}

pub(crate) fn function(name: &str) -> Option<F> {
    Some(match name {
        "abs" => F::Abs,
        "max" | "Swift.max" => F::Max,
        "min" | "Swift.min" => F::Min,
        "sqrt" => F::Sqrt,
        "pow" => F::Pow,
        "floor" => F::Floor,
        "ceil" => F::Ceil,
        "zip" => F::Zip,
        "String" => F::TStr,
        "Int" => F::TInt,
        "Double" | "Float" | "CGFloat" => F::TFloat,
        "Bool" => F::TBool,
        "Array" => F::TList,
        "Set" => F::TSet,
        "Dictionary" => F::TDict,
        "+" => F::OpAdd,
        "-" => F::OpSub,
        "*" => F::OpMul,
        "==" => F::OpEq,
        "!=" => F::OpNe,
        "<" => F::OpLt,
        "<=" => F::OpLe,
        ">" => F::OpGt,
        ">=" => F::OpGe,
        "!" => F::OpNot,
        _ => return None,
    })
}

/// `name(a:b:)`; the arguments without a word are left out.
fn full(name: &str, args: &Args, names: &Names) -> String {
    if args.named.is_empty() {
        return name.to_owned();
    }
    let words: String = args.named.iter().map(|(n, _)| format!("{}:", names.text(*n))).collect();
    format!("{name}({words})")
}

impl M<'_> {
    /// Inside a type, `self.a` and `a` are the same thing.
    pub(super) fn swift_own(&self, fr: &Frame, object: NodeId) -> bool {
        let tree = self.progs[fr.prog as usize].tree;
        tree.lang == Lang::Swift && tree.node(object).kind == Kind::This && matches!(fr.this, None | Some(V::Sym(_)))
    }

    /// A member of the type around, seen from its own code.
    pub(super) fn lookup_own(&mut self, prog: u8, name: Name) -> Res<V> {
        self.module_name(prog, name)
    }

    fn picked(&mut self, items: Vec<V>, text: bool) -> Res<V> {
        if !text {
            return self.list(items);
        }
        let mut s = String::new();
        for v in items {
            s += &self.text(&v)?;
        }
        self.string(s)
    }

    /// The first place where `x` goes: `by` says who comes first.
    fn swift_sorted(&mut self, items: Vec<V>, by: &V) -> Res<Vec<V>> {
        let mut out: Vec<V> = Vec::new();
        for x in items {
            let (mut lo, mut hi) = (0, out.len());
            while lo < hi {
                let mid = (lo + hi) / 2;
                let before = self.call(by, Args::of(vec![x.clone(), out[mid].clone()]))?;
                if self.truthy(&before)? { hi = mid } else { lo = mid + 1 }
            }
            out.insert(lo, x);
        }
        Ok(out)
    }

    /// The same list for a `var` is another one: Swift copies it.
    pub(super) fn swift_copy(&mut self, tree: &Tree, from: NodeId, v: V) -> Res<V> {
        if self.meter.is_some() || !matches!(tree.node(from).kind, Kind::Name | Kind::Member | Kind::Index) {
            return Ok(v);
        }
        match self.look(&v)? {
            V::Ref(id) => match self.obj(id).clone() {
                obj @ (Obj::List(_) | Obj::Map(..) | Obj::Set(_)) => self.alloc(obj),
                _ => Ok(v),
            },
            _ => Ok(v),
        }
    }

    /// `if let a = b`, `if case .a(let b) = c`: did it work?
    pub(super) fn swift_let(&mut self, fr: &mut Frame, n: NodeId) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let (Some(target), Some(value)) = (tree.child(n, Role::Target), tree.child(n, Role::Value)) else { return Ok(V::Null) };
        let v = self.eval(fr, value)?;
        if tree.node(target).kind != Kind::Name {
            return self.matches(fr, target, &v).map(V::Bool);
        }
        if self.swift_null(tree, value, &v)? {
            return Ok(V::Bool(false));
        }
        self.assign(fr, target, v, true)?;
        Ok(V::Bool(true))
    }

    /// Is it nothing? `a?.b ?? c` asks it of `a`, and says nothing of `b`.
    pub(super) fn swift_null(&mut self, tree: &Tree, from: NodeId, v: &V) -> Res<bool> {
        let mut at = Some(from).filter(|_| tree.lang == Lang::Swift);
        let mut asked = false;
        while let Some(id) = at {
            asked |= tree.node(id).is(flag::OPTIONAL);
            at = tree.child(id, Role::Callee).or_else(|| tree.child(id, Role::Object));
        }
        if asked && matches!(v, V::Sym(id) if matches!(self.world.node(*id), P::Attr(..) | P::Call(..))) {
            return Ok(self.look(v)?.is_null());
        }
        self.null_test(v)
    }

    /// `counts[word, default: 0]`
    pub(super) fn swift_default(&mut self, fr: &mut Frame, n: NodeId, keys: &[NodeId], c: &V) -> Res<Option<V>> {
        let tree = self.progs[fr.prog as usize].tree;
        let &[key, other] = keys else { return Ok(None) };
        if tree.lang != Lang::Swift || tree.node(other).kind != Kind::NamedArg || tree.name(other) != "default" {
            return Ok(None);
        }
        let key = self.eval(fr, key)?;
        let c = self.need(c, kind::MAP | kind::OBJ, kind::MAP)?;
        let v = self.index(&c, &key)?;
        self.real(fr, n);
        if !self.null_test(&v)? {
            return Ok(Some(v));
        }
        self.eval(fr, other).map(Some)
    }

    /// A method that changes its receiver: a text is another one after it, and
    /// `lists[key, default: []].append(x)` puts the list in its place.
    pub(super) fn swift_changed(&mut self, fr: &mut Frame, object: NodeId, recv: &V, name: Name, args: &Args) -> Res<Option<V>> {
        let name = full(&self.names.text(name), args, &self.names);
        if !matches!(&*name, "append" | "append(contentsOf:)" | "insert" | "insert(at:)" | "removeAll" | "removeLast" | "popLast" | "removeFirst") {
            return Ok(None);
        }
        if self.unknown(recv).is_some() {
            return Ok(None);
        }
        let tree = self.progs[fr.prog as usize].tree;
        if let V::Str(old) = self.look(recv)? {
            let more = args.pos.first().or_else(|| args.named.first().map(|(_, v)| v)).cloned();
            let mut rest: Vec<char> = old.chars().collect();
            let (new, out) = match (&*name, more) {
                ("append" | "append(contentsOf:)", Some(more)) => {
                    let before = self.before();
                    let new = self.binary(Op::Add, &V::Str(old), &more)?;
                    self.in_place(before);
                    (new, V::Null)
                }
                ("removeAll", None) => (V::str(""), V::Null),
                ("removeLast" | "popLast", None) => match rest.pop() {
                    Some(c) => (V::Str(rest.into_iter().collect::<String>().into()), V::str(&c.to_string())),
                    None if &*name == "popLast" => return Ok(Some(V::Null)),
                    None => return self.fail(Fail::Index),
                },
                ("removeFirst", None) if !rest.is_empty() => {
                    let c = rest.remove(0);
                    (V::Str(rest.into_iter().collect::<String>().into()), V::str(&c.to_string()))
                }
                _ => return Err(Stop::Unsupported("change of a text".into())),
            };
            self.assign(fr, object, new, false)?;
            return Ok(Some(out));
        }
        let filled = tree.node(object).kind == Kind::Index && tree.with_role(object, Role::Index).any(|i| tree.name(i) == "default");
        if let (true, V::Ref(_)) = (filled, recv) {
            self.assign(fr, object, recv.clone(), false)?;
        }
        Ok(None)
    }

    /// `recv.name(…)` where the common library does not have it under one name.
    pub(super) fn swift_method(&mut self, recv: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let text = full(name, args, &self.names);
        if let V::Sym(id) = recv {
            let k = receiver(&text);
            if k != 0 && self.world.hint(*id).kinds == 0 {
                self.typed(*id, k, k)?;
            }
        }
        let c = self.look(recv)?;
        if c.is_null() {
            // `a?.b.c()` is nothing as soon as `a` is.
            return Ok(Some(V::Null));
        }
        if matches!(c, V::Sym(_)) {
            return Ok(None);
        }
        let k = self.kind(&c);
        let pos = |i: usize| args.pos.get(i).cloned().unwrap_or(V::Null);
        let word = |i: usize| args.named.get(i).map_or(V::Null, |(_, v)| v.clone());
        let to = |m: &mut Self, f: F, all: Vec<V>| m.lib(f, Args::of(all), site);
        let string = k == kind::STR;
        let many = k & (SEQ | kind::SET | kind::MAP) != 0;
        // The block may come after the arguments, without its word.
        let by = || args.named.last().map(|(_, v)| v.clone()).or_else(|| args.pos.last().cloned()).unwrap_or(V::Null);
        let given = matches!(by(), V::Ref(id) if matches!(self.obj(id), Obj::Closure(_) | Obj::Partial(..) | Obj::Bound(..))) || matches!(by(), V::Lib(_));
        Ok(Some(match &*text {
            "first(where:)" if many => to(self, F::FindWhere, vec![c, word(0)])?,
            "first" if many && given => to(self, F::FindWhere, vec![c, pos(0)])?,
            "last(where:)" if many => {
                let mut items = self.drain(&c)?;
                items.reverse();
                let items = self.list(items)?;
                to(self, F::FindWhere, vec![items, word(0)])?
            }
            "firstIndex(where:)" | "firstIndex(of:)" if many => {
                let f = if text.ends_with("(of:)") { F::IndexOf } else { F::FindIndexWhere };
                match to(self, f, vec![c, word(0)])? {
                    V::Int(-1) => V::Null,
                    v => v,
                }
            }
            "firstIndex" if many && given => match to(self, F::FindIndexWhere, vec![c, pos(0)])? {
                V::Int(-1) => V::Null,
                v => v,
            },
            "contains(where:)" if many => to(self, F::Any, vec![c, word(0)])?,
            "contains" if many && given => to(self, F::Any, vec![c, pos(0)])?,
            "sorted(by:)" | "sorted" if many && given => {
                let items = self.drain(&c)?;
                let out = self.swift_sorted(items, &by())?;
                self.list(out)?
            }
            "sort(by:)" | "sort" if k == kind::LIST && given => {
                let items = self.drain(&c)?;
                let out = self.swift_sorted(items, &by())?;
                self.swift_put(&c, out)?
            }
            "min(by:)" | "max(by:)" | "min" | "max" if many && given => {
                let mut best: Option<V> = None;
                for x in self.drain(&c)? {
                    let better = match &best {
                        None => true,
                        Some(b) => {
                            let pair = if text.starts_with("min") { vec![x.clone(), b.clone()] } else { vec![b.clone(), x.clone()] };
                            let v = self.call(&by(), Args::of(pair))?;
                            self.truthy(&v)?
                        }
                    };
                    if better {
                        best = Some(x);
                    }
                }
                best.unwrap_or(V::Null)
            }
            "min" | "max" if many && args.pos.is_empty() && self.drain(&c)?.is_empty() => V::Null,
            "removeAll(where:)" | "removeAll" if k == kind::LIST && given => {
                let kept = to(self, F::Reject, vec![c.clone(), by()])?;
                let kept = self.drain(&kept)?;
                self.swift_put(&c, kept)?
            }
            "compactMap" if many => {
                let all = to(self, F::Map, vec![c, pos(0)])?;
                to(self, F::Compact, vec![all])?
            }
            "filter" if k == kind::MAP || k == kind::SET => {
                let items = self.drain(&c)?;
                let items = self.list(items)?;
                let kept = to(self, F::Filter, vec![items, by()])?;
                to(self, if k == kind::MAP { F::TDict } else { F::TSet }, vec![kept])?
            }
            "mapValues" if k == kind::MAP => {
                let mut pairs = Vec::new();
                for pair in self.drain(&c)? {
                    let mut pair = self.drain(&pair)?;
                    let v = self.call(&pos(0), Args::of(vec![pair.pop().unwrap_or(V::Null)]))?;
                    let pair = vec![pair.pop().unwrap_or(V::Null), v];
                    pairs.push(self.alloc(Obj::Tuple(pair))?);
                }
                let pairs = self.list(pairs)?;
                to(self, F::TDict, vec![pairs])?
            }
            "reduce(into:)" if many => {
                let scope = word(0);
                let start = match self.look(&scope)? {
                    V::Ref(id) => {
                        let obj = self.obj(id).clone();
                        self.alloc(obj)?
                    }
                    // A number changed in place: nobody would see it.
                    _ => return Err(Stop::Unsupported("reduce into a scalar".into())),
                };
                for x in self.drain(&c)? {
                    self.call(&pos(0), Args::of(vec![start.clone(), x]))?;
                }
                start
            }
            "joined(separator:)" if many => to(self, F::JoinRev, vec![c, word(0)])?,
            "joined" if many => {
                let items = self.drain(&c)?;
                let texts = matches!(items.first().map(|v| self.look(v)).transpose()?, None | Some(V::Str(_)));
                if texts { to(self, F::JoinRev, vec![c, V::str("")])? } else { to(self, F::Flatten, vec![c])? }
            }
            "append(contentsOf:)" if k == kind::LIST => to(self, F::Extend, vec![c, word(0)])?,
            "insert(at:)" if k == kind::LIST => to(self, F::Insert, vec![c, word(0), pos(0)])?,
            "remove(at:)" if k == kind::LIST => {
                let i = word(0);
                match self.look(&i)? {
                    V::Int(at) if at < 0 || at >= self.drain(&c)?.len() as i128 => return self.fail(Fail::Index),
                    _ => to(self, F::RemoveAt, vec![c, i])?,
                }
            }
            "removeLast" | "removeFirst" | "popLast" if k == kind::LIST && args.pos.is_empty() => {
                if self.drain(&c)?.is_empty() {
                    return if &*text == "popLast" { Ok(Some(V::Null)) } else { self.fail(Fail::Index) };
                }
                to(self, if &*text == "removeFirst" { F::PopFront } else { F::Pop }, vec![c])?
            }
            "swapAt" if k == kind::LIST => {
                let (a, b) = (self.index(&c, &pos(0))?, self.index(&c, &pos(1))?);
                self.set_index(&c, &pos(0), b)?;
                self.set_index(&c, &pos(1), a)?;
                V::Null
            }
            "dropFirst" | "dropLast" | "prefix" | "suffix" if string || k & SEQ != 0 => {
                let n = if args.pos.is_empty() { V::Int(1) } else { self.look(&pos(0))? };
                let V::Int(n) = n else { return Ok(None) };
                if n < 0 {
                    return self.fail(Fail::Index);
                }
                let items = self.drain(&c)?;
                let n = (n as usize).min(items.len());
                let rest = items.len() - n;
                let part = match &*text {
                    "dropFirst" => &items[n..],
                    "dropLast" => &items[..rest],
                    "prefix" => &items[..n],
                    _ => &items[rest..],
                };
                self.picked(part.to_vec(), string)?
            }
            "prefix(while:)" if k & SEQ != 0 => to(self, F::TakeWhile, vec![c, word(0)])?,
            "drop(while:)" if k & SEQ != 0 => to(self, F::DropWhile, vec![c, word(0)])?,
            "removeValue(forKey:)" if k == kind::MAP => to(self, F::PopKey, vec![c, word(0), V::Null])?,
            "updateValue(forKey:)" if k == kind::MAP => {
                let old = self.index(&c, &word(0))?;
                self.set_index(&c, &word(0), pos(0))?;
                old
            }
            "insert" if k == kind::SET => {
                let new = !self.contains(&c, &pos(0))?;
                to(self, F::Add, vec![c, pos(0)])?;
                self.alloc(Obj::Tuple(vec![V::Bool(new), pos(0)]))?
            }
            "remove" if k == kind::SET => {
                let had = self.contains(&c, &pos(0))?;
                to(self, F::Discard, vec![c, pos(0)])?;
                if had { pos(0) } else { V::Null }
            }
            "isSubset(of:)" if k == kind::SET => to(self, F::IsSubset, vec![c, word(0)])?,
            "isSuperset(of:)" if k == kind::SET => to(self, F::IsSuperset, vec![c, word(0)])?,
            "isDisjoint(with:)" if k == kind::SET => to(self, F::IsDisjoint, vec![c, word(0)])?,
            "split(separator:)" if string => {
                let parts = to(self, F::Split, vec![c, word(0)])?;
                let mut out = Vec::new();
                for part in self.drain(&parts)? {
                    if !matches!(self.look(&part)?, V::Str(s) if s.is_empty()) {
                        out.push(part);
                    }
                }
                self.list(out)?
            }
            "components(separatedBy:)" if string && matches!(self.look(&word(0))?, V::Str(_)) => to(self, F::Split, vec![c, word(0)])?,
            "replacingOccurrences(of:with:)" if string => to(self, F::Replace, vec![c, word(0), word(1)])?,
            "trimmingCharacters(in:)" if string => {
                let mut what = String::new();
                self.canon(&word(0), &mut what, 0)?;
                let spaces = self.global(".whitespacesAndNewlines");
                let mut wanted = String::new();
                self.canon(&V::Sym(spaces), &mut wanted, 0)?;
                if what != wanted {
                    return Ok(None);
                }
                to(self, F::Strip, vec![c])?
            }
            "isMultiple(of:)" if k == kind::INT => {
                let n = self.binary(Op::Mod, &c, &word(0))?;
                V::Bool(self.eq(&n, &V::Int(0))?)
            }
            "rounded" if k & kind::NUM != 0 && args.pos.is_empty() => to(self, F::Round, vec![c])?,
            // `optional.map { … }`: it is there.
            "map" | "flatMap" if k & kind::NUM != 0 && given => self.call(&pos(0), Args::of(vec![c]))?,
            _ => return Ok(None),
        }))
    }

    fn swift_put(&mut self, list: &V, items: Vec<V>) -> Res<V> {
        self.lib(F::Clear, Args::of(vec![list.clone()]), 0)?;
        let items = self.list(items)?;
        self.lib(F::Extend, Args::of(vec![list.clone(), items]), 0)?;
        Ok(V::Null)
    }

    /// `name(…)` of the standard library.
    pub(super) fn swift_function(&mut self, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let text = full(name, args, &self.names);
        let pos = |i: usize| args.pos.get(i).cloned().unwrap_or(V::Null);
        let word = |i: usize| args.named.get(i).map_or(V::Null, |(_, v)| v.clone());
        let known = match args.pos.first() {
            Some(v) => self.look(v)?,
            None => V::Undef,
        };
        Ok(Some(match &*text {
            "String" => match &known {
                V::Undef => V::str(""),
                V::Ref(id) if matches!(self.obj(*id), Obj::List(_)) => {
                    let all = self.drain(&known)?;
                    self.picked(all, true)?
                }
                V::Sym(_) => return Ok(None),
                _ => V::Str(self.text(&known)?.into()),
            },
            "String(describing:)" => match self.look(&word(0))? {
                V::Sym(_) => return Ok(None),
                v => V::Str(self.text(&v)?.into()),
            },
            "String(repeating:count:)" => self.lib(F::Repeat, Args::of(vec![word(0), word(1)]), site)?,
            "Int" | "Double" | "Float" if matches!(known, V::Str(_)) => {
                let V::Str(s) = &known else { return Ok(None) };
                let found = if name == "Int" { s.parse::<i64>().ok().map(|i| V::Int(i.into())) } else { s.parse::<f64>().ok().map(|f| self.float(f)) };
                found.unwrap_or(V::Null)
            }
            "Int" | "Double" | "Float" | "CGFloat" if matches!(known, V::Int(_) | V::Float(_)) => self.lib(if name == "Int" { F::TInt } else { F::TFloat }, args.clone(), site)?,
            "Array" | "Set" | "Dictionary" if args.pos.len() < 2 => {
                let f = match name {
                    "Array" => F::TList,
                    "Set" => F::TSet,
                    _ => F::TDict,
                };
                self.lib(f, args.clone(), site)?
            }
            "Dictionary(uniqueKeysWithValues:)" => self.lib(F::TDict, Args::of(vec![word(0)]), site)?,
            "Dictionary(grouping:by:)" => self.lib(F::GroupByMap, Args::of(vec![word(0), word(1)]), site)?,
            "Dictionary(grouping:)" => self.lib(F::GroupByMap, Args::of(vec![word(0), pos(0)]), site)?,
            "Array(repeating:count:)" => {
                let V::Int(n) = self.look(&word(1))? else { return Ok(None) };
                if n < 0 {
                    return self.fail(Fail::Index);
                }
                self.room(n, 16)?;
                let one = self.look(&word(0))?;
                let mut all = Vec::new();
                for _ in 0..n {
                    // Each is its own.
                    all.push(match &one {
                        V::Ref(id) => {
                            let obj = self.obj(*id).clone();
                            self.alloc(obj)?
                        }
                        v => v.clone(),
                    });
                }
                self.list(all)?
            }
            "stride(from:to:by:)" | "stride(from:through:by:)" => {
                let (V::Int(a), V::Int(b), V::Int(s)) = (self.look(&word(0))?, self.look(&word(1))?, self.look(&word(2))?) else { return Ok(None) };
                if s == 0 {
                    return self.fail(Fail::Value);
                }
                let end = if text.contains("through") { b + s.signum() } else { b };
                self.alloc(Obj::Range(a, end, s))?
            }
            "max" | "min" if args.pos.len() > 1 => self.lib(if name == "max" { F::Max } else { F::Min }, args.clone(), site)?,
            "fatalError" | "preconditionFailure" => return self.fail(Fail::Assert),
            "precondition" | "assert" => {
                if self.truthy(&known)? { V::Null } else { return self.fail(Fail::Assert) }
            }
            _ => return Ok(None),
        }))
    }

    /// Does what is thrown go to `catch E.a`, `catch let e as E`?
    pub(super) fn swift_catches(caught: &str, raised: &str) -> bool {
        caught == "Error" || raised == caught || raised.strip_prefix(caught).is_some_and(|r| r.starts_with('.')) || caught.ends_with(raised) && raised.starts_with('.')
    }

    /// The case of an enumeration that `v` was written with: `E.a`, `E.a(b)` where the file declares it.
    pub(super) fn swift_case(&self, v: &V) -> Option<String> {
        let V::Sym(id) = v else { return None };
        if self.r.lang != Lang::Swift {
            return None;
        }
        let (at, given) = match self.world.node(*id) {
            P::Call(callee, ..) => (callee, true),
            _ => (*id, false),
        };
        let P::Attr(of, case, _) = self.world.node(at) else { return None };
        let P::Global(class) = self.world.node(of) else { return None };
        let text = self.names.text(case);
        let declared = self.progs.iter().any(|p| {
            let Some(body) = p.classes.get(&class).and_then(|c| p.tree.child(*c, Role::Body)) else { return false };
            p.tree.children(body).any(|c| match p.tree.node(c).kind {
                Kind::Function => given && p.tree.name(c) == &*text && p.tree.child(c, Role::Body).is_none(),
                Kind::Let => !given && p.tree.child(c, Role::Value).is_none() && p.tree.with_role(c, Role::Target).any(|t| p.tree.name(t) == &*text),
                _ => false,
            })
        });
        declared.then(|| text.to_string())
    }

    /// `throw E.a`, `throw E(…)`, `throw .a`
    pub(super) fn swift_thrown(&self, mut id: PathId) -> String {
        let mut parts: Vec<Rc<str>> = Vec::new();
        loop {
            match self.world.node(id) {
                P::Call(callee, ..) => id = callee,
                P::Attr(of, n, _) => {
                    parts.insert(0, self.names.text(n));
                    id = of;
                }
                P::Global(n) => {
                    parts.insert(0, self.names.text(n));
                    return parts.join(".");
                }
                _ => return "Error".into(),
            }
        }
    }

    /// The parameters of a function of Swift take their arguments by their words.
    pub(super) fn swift_params(&mut self, fr: &mut Frame, func: NodeId, args: Args) -> Res<()> {
        let tree = self.progs[fr.prog as usize].tree;
        let params: Vec<NodeId> = tree.with_role(func, Role::Param).collect();
        let lambda = tree.node(func).is(flag::LAMBDA);
        let mut pos = std::collections::VecDeque::from(args.pos);
        let mut named = std::collections::VecDeque::from(args.named);
        // `pairs.map { key, value in … }`
        if lambda && params.len() > 1 && pos.len() == 1 {
            if let V::Ref(id) = self.look(&pos[0])? {
                if let Obj::Tuple(all) = self.obj(id) {
                    pos = all.clone().into();
                }
            }
        }
        for param in params {
            let node = *tree.node(param);
            if node.op == Op::RefMut {
                let whole = matches!(pos.front(), Some(V::Ref(_))) || lambda;
                if !whole {
                    return Err(Stop::Unsupported("inout".into()));
                }
            }
            let word = tree.child(param, Role::Key).map_or(tree.name(param), |k| tree.name(k));
            let name = self.sym(fr.prog, param);
            let next = named.front().is_some_and(|(n, _)| &*self.names.text(*n) == word);
            let block = tree.child(param, Role::Type).is_some_and(|t| tree.name(t).contains("->"));
            let value = if node.is(flag::VARIADIC) {
                let mut all: Vec<V> = if next { named.pop_front().map(|(_, v)| v).into_iter().collect() } else { vec![] };
                all.extend(std::mem::take(&mut pos));
                self.list(all)?
            } else if next {
                named.pop_front().map_or(V::Null, |(_, v)| v)
            } else if !pos.is_empty() && (lambda || word == "_" || block) {
                pos.pop_front().unwrap_or(V::Null)
            } else if let Some(default) = tree.child(param, Role::Default) {
                self.eval(fr, default)?
            } else if tree.child(param, Role::Type).is_some_and(|t| tree.name(t).ends_with('?')) && lambda {
                V::Null
            } else {
                // Another function of the same name.
                return Err(Stop::Unsupported("overload".into()));
            };
            match tree.child(param, Role::Pattern) {
                Some(pattern) => self.assign(fr, pattern, value, true)?,
                None => fr.scope.declare(name, value),
            }
        }
        if !lambda && !(pos.is_empty() && named.is_empty()) {
            return Err(Stop::Unsupported("overload".into()));
        }
        Ok(())
    }
}
