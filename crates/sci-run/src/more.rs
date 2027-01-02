//! Collections that hold a fix to slow code: sets and maps made from a list,
//! and texts built piece by piece.
use crate::interp::{Args, M};
use crate::library::F;
use crate::value::{Obj, Res, V};
use crate::types::Ty;
use crate::world::kind;
use sci_uast::{Kind, Lang, NodeId, Role, Tree};

const BUILDERS: &[&str] = &["StringBuilder", "System.Text.StringBuilder", "strings.Builder", "bytes.Buffer"];

/// What Go gives for a key that a map of this type does not hold.
pub(crate) fn zero(map: &Ty) -> Option<V> {
    Some(V::Lib(match map.each.as_ref()?.hint.kinds {
        kind::LIST => F::TList,
        kind::STR => F::TStr,
        kind::BOOL => F::TBool,
        _ => return None,
    }))
}

/// `xs` of `xs.begin(), xs.end()`.
fn range_of(tree: &Tree, first: NodeId, last: NodeId) -> Option<NodeId> {
    let side = |n: NodeId, names: [&str; 2]| {
        let callee = tree.child(n, Role::Callee).filter(|c| tree.node(n).kind == Kind::Call && tree.node(*c).kind == Kind::Member)?;
        names.contains(&tree.name(callee)).then(|| tree.child(callee, Role::Object))?
    };
    let (a, b) = (side(first, ["begin", "cbegin"])?, side(last, ["end", "cend"])?);
    let (x, y) = (tree.subtree(a), tree.subtree(b));
    let same = x.len() == y.len() && x.zip(y).all(|(p, q)| tree.node(p).kind == tree.node(q).kind && tree.name(p) == tree.name(q));
    same.then_some(a)
}

/// The list and the value of `std::find(xs.begin(), xs.end(), x) == xs.end()`.
pub(crate) fn std_find(tree: &Tree, l: NodeId, r: NodeId) -> Option<(NodeId, NodeId)> {
    let callee = tree.child(l, Role::Callee)?;
    let args: Vec<NodeId> = tree.with_role(l, Role::Arg).collect();
    let [first, last, x] = args[..] else { return None };
    (tree.name(callee) == "find").then_some(())?;
    range_of(tree, first, r)?;
    Some((range_of(tree, first, last)?, x))
}

/// `std::unordered_set<T>(xs.begin(), xs.end())`.
pub(crate) fn from_range(tree: &Tree, call: NodeId) -> Option<(F, NodeId)> {
    if tree.lang != Lang::Cpp {
        return None;
    }
    let args: Vec<NodeId> = tree.with_role(call, Role::Arg).collect();
    let [first, last] = args[..] else { return None };
    let callee = tree.child(call, Role::Callee)?;
    let named = if tree.node(callee).kind == Kind::Index { tree.child(callee, Role::Object)? } else { callee };
    let f = match tree.name(named) {
        "unordered_set" | "set" => F::TSet,
        "vector" | "deque" => F::Collect,
        _ => return None,
    };
    Some((f, range_of(tree, first, last)?))
}

impl M<'_> {
    /// `o[1]` and `o["1"]` are the same entry of an object.
    pub(crate) fn key_is_text(&self) -> bool {
        matches!(self.r.lang, Lang::JavaScript | Lang::TypeScript)
    }

    /// `f(…)` for the functions `library` does not hold.
    pub(crate) fn more_function(&mut self, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        if crate::jvm::is(self.r.lang) {
            return self.jvm_function(name, args, site);
        }
        let first = args.pos.first().cloned();
        Ok(Some(match (self.r.lang, name, first) {
            (Lang::CSharp, "StringBuilder" | "System.Text.StringBuilder", first) => {
                let text = match first.map(|v| self.look(&v)).transpose()? {
                    Some(V::Str(s)) => V::Str(s),
                    _ => V::str(""),
                };
                let class = self.global("StringBuilder");
                let field = self.names.id("<text>");
                self.alloc(Obj::Object(Some(V::Sym(class)), vec![(field, text)]))?
            }
            // A missing key was already read as null.
            (Lang::Php, "isset", Some(_)) => {
                let mut all = true;
                for v in &args.pos {
                    all &= !self.look(v)?.is_null();
                }
                V::Bool(all)
            }
            (Lang::Php, "array_flip" | "array_fill_keys", Some(list)) => {
                let mut pairs = Vec::new();
                for (i, v) in self.drain(&list)?.into_iter().enumerate() {
                    let value = if name == "array_flip" { V::Int(i as i128) } else { args.pos.get(1).cloned().unwrap_or(V::Null) };
                    pairs.push((v, value));
                }
                self.keyed(pairs)?
            }
            (Lang::Rust, "VecDeque.from" | "HashSet.from_iter" | "std.collections.VecDeque.from", Some(list)) => {
                self.lib(if name.starts_with("Hash") { F::TSet } else { F::Collect }, Args::of(vec![list]), site)?
            }
            (Lang::Rust, "std.collections.HashSet.new", _) => self.alloc(Obj::Set(vec![]))?,
            _ => return Ok(None),
        }))
    }

    /// A map of `pairs`; the last one wins.
    fn keyed(&mut self, pairs: Vec<(V, V)>) -> Res<V> {
        let map = self.alloc(Obj::Map(vec![], None))?;
        for (k, v) in pairs {
            self.lib(F::SetKey, Args::of(vec![map.clone(), k, v]), 0)?;
        }
        if let (Some(m), V::Ref(id)) = (&mut self.meter, &map) {
            if let Obj::Map(v, _) = &self.run.heap[*id as usize].obj {
                m.work.hashed += v.len() as u64;
            }
        }
        Ok(map)
    }

    /// `c.name(…)` for the methods `library` does not hold.
    pub(crate) fn more_method(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let own = match c {
            V::Str(_) => crate::jvm::is(self.r.lang),
            V::Int(_) | V::Float(_) => self.r.lang == Lang::Kotlin,
            _ => false,
        };
        if own {
            return self.jvm_method(c, name, args, site);
        }
        let V::Ref(id) = c else { return Ok(None) };
        let call = |m: &mut Self, f: &V, x: &V| m.call(f, Args::of(vec![x.clone()]));
        match self.obj(*id).clone() {
            Obj::Object(Some(V::Sym(class)), fields) => {
                let class = self.type_name(class);
                if BUILDERS.contains(&&*class) {
                    let field = self.names.id("<text>");
                    let old = fields.iter().find(|(n, _)| *n == field).map_or(V::str(""), |(_, v)| v.clone());
                    return self.builder(c, &old, name, args);
                }
                Ok(None)
            }
            _ if crate::jvm::is(self.r.lang) => self.jvm_method(c, name, args, site),
            Obj::List(_) | Obj::Tuple(_) | Obj::Set(_) => Ok(Some(match (self.r.lang, name, args.pos.first()) {
                (Lang::CSharp, "ToHashSet", _) | (Lang::Ruby, "to_set", _) => self.lib(F::TSet, Args::of(vec![c.clone()]), site)?,
                (Lang::CSharp, "FirstOrDefault" | "Find", Some(_)) => {
                    let mut all = args.clone();
                    all.pos.insert(0, c.clone());
                    self.lib(F::FindWhere, all, site)?
                }
                (Lang::CSharp, "Exists", Some(_)) => {
                    let mut all = args.clone();
                    all.pos.insert(0, c.clone());
                    self.lib(F::Any, all, site)?
                }
                (Lang::Ruby, "concat", Some(more)) if args.pos.len() == 1 => {
                    self.lib(F::Extend, Args::of(vec![c.clone(), more.clone()]), site)?;
                    c.clone()
                }
                (Lang::CSharp, "DistinctBy", Some(f)) => {
                    let (mut keys, mut out): (Vec<V>, Vec<V>) = Default::default();
                    for x in self.drain(c)? {
                        let k = call(self, f, &x)?;
                        if !self.has(&keys, &k)? {
                            keys.push(k);
                            out.push(x);
                        }
                    }
                    self.list(out)?
                }
                (Lang::CSharp, "ToDictionary", Some(f)) | (Lang::Ruby, "index_by" | "to_h", Some(f)) => {
                    let mut pairs = Vec::new();
                    for x in self.drain(c)? {
                        let k = call(self, f, &x)?;
                        if name == "to_h" {
                            let pair = self.drain(&k)?;
                            let [k, v] = &pair[..] else { return Ok(None) };
                            pairs.push((k.clone(), v.clone()));
                            continue;
                        }
                        let v = match args.pos.get(1) {
                            Some(g) => call(self, g, &x)?,
                            None => x,
                        };
                        pairs.push((k, v));
                    }
                    self.keyed(pairs)?
                }
                (Lang::CSharp, "ToLookup", Some(_)) => {
                    let mut all = args.clone();
                    all.pos.insert(0, c.clone());
                    let map = self.lib(F::GroupByMap, all, site)?;
                    // A key nobody has gives nothing.
                    if let V::Ref(id) = &map {
                        if let Obj::Map(_, zero) = &mut self.run.heap[*id as usize].obj {
                            *zero = Some(V::Lib(F::TList));
                        }
                    }
                    map
                }
                (Lang::Cpp, "count" | "contains", Some(x)) if matches!(self.obj(*id), Obj::Set(_)) => {
                    let found = self.lib(F::Contains, Args::of(vec![c.clone(), x.clone()]), site)?;
                    let found = self.truthy(&found)?;
                    if name == "count" { V::Int(found as i128) } else { V::Bool(found) }
                }
                (Lang::Rust, "pop_front", None) => self.lib(F::PopFront, Args::of(vec![c.clone()]), site)?,
                _ => return Ok(None),
            })),
            _ => Ok(None),
        }
    }

    fn builder(&mut self, c: &V, old: &V, name: &str, args: &Args) -> Res<Option<V>> {
        let V::Str(old) = old else { return Ok(None) };
        let more = match (name, args.pos.first()) {
            ("ToString" | "String" | "toString", None) => {
                self.joined(old.len());
                return Ok(Some(V::Str(old.clone())));
            }
            ("Len" | "length", None) => return Ok(Some(V::Int(old.len() as i128))),
            ("Reset", None) => {
                let V::Ref(id) = c else { return Ok(None) };
                let (class, field) = (self.global("strings.Builder"), self.names.id("<text>"));
                *self.touch(*id) = Obj::Object(Some(V::Sym(class)), vec![(field, V::str(""))]);
                return Ok(Some(V::Null));
            }
            ("Grow" | "EnsureCapacity", _) => return Ok(Some(V::Null)),
            ("WriteByte" | "WriteRune", Some(x)) => {
                // A byte or rune is the number of its character.
                let x = self.look(x)?;
                match x {
                    V::Int(n) => u32::try_from(n).ok().and_then(char::from_u32).map_or_else(String::new, |c| c.to_string()),
                    ref v => self.text(v)?.to_string(),
                }
            }
            ("Write", Some(x)) => {
                let mut s = String::new();
                for item in self.drain(x)? {
                    let item = self.look(&item)?;
                    s.push_str(&match item {
                        V::Int(n) => u32::try_from(n).ok().and_then(char::from_u32).map_or_else(String::new, |c| c.to_string()),
                        ref v => self.text(v)?.to_string(),
                    });
                }
                s
            }
            ("AppendLine", None) => "\n".to_owned(),
            ("append", Some(_)) if args.pos.len() > 1 => return Err(crate::value::Stop::Unsupported("a part of a text".into())),
            ("Append" | "WriteString" | "AppendLine" | "append", Some(x)) => {
                let x = self.look(x)?;
                let mut s = if x.is_null() && !crate::jvm::is(self.r.lang) { String::new() } else { self.text(&x)?.to_string() };
                if name == "AppendLine" {
                    s.push('\n');
                }
                s
            }
            _ => return Ok(None),
        };
        self.joined(more.len());
        let V::Ref(id) = c else { return Ok(None) };
        let (class, field) = (self.global(if self.r.lang == Lang::Go { "strings.Builder" } else { "StringBuilder" }), self.names.id("<text>"));
        *self.touch(*id) = Obj::Object(Some(V::Sym(class)), vec![(field, V::Str(format!("{old}{more}").into()))]);
        Ok(Some(c.clone()))
    }
}
