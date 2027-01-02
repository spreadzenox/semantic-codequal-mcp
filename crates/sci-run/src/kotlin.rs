//! What Kotlin adds to its texts, lists and maps, over what Java has.
use crate::interp::{Args, M};
use crate::library::F;
use crate::rules::Fail;
use crate::value::{Obj, Raise, Res, Stop, V};
use sci_uast::{flag, Kind, NodeId, Op, Role, Tree};

impl M<'_> {
    fn thrown<T>(&mut self, ty: &str) -> Res<T> {
        let value = self.alloc(Obj::Exc(ty.into(), vec![]))?;
        Err(Stop::Raise(Raise { ty: ty.into(), value, domain: false }))
    }

    /// `f` of each value: the truth of what it gives.
    fn holds(&mut self, f: &V, x: &V) -> Res<bool> {
        let v = self.call(f, Args::of(vec![x.clone()]))?;
        self.truthy(&v)
    }

    pub(crate) fn is_null(&mut self, v: &V) -> Res<bool> {
        Ok(self.look(v)?.is_null())
    }

    fn pair(&mut self, a: V, b: V) -> Res<V> {
        self.alloc(Obj::Tuple(vec![a, b]))
    }

    /// A map of pairs, the last of a key wins.
    fn mapped(&mut self, pairs: Vec<(V, V)>, site: NodeId) -> Res<V> {
        let map = self.alloc(Obj::Map(vec![], None))?;
        for (k, v) in pairs {
            self.lib(F::SetKey, Args::of(vec![map.clone(), k, v]), site)?;
        }
        Ok(map)
    }

    fn pairs(&mut self, list: &V) -> Res<Vec<(V, V)>> {
        let mut out = Vec::new();
        for pair in self.drain(list)? {
            match self.drain(&pair)?.as_slice() {
                [k, v] => out.push((k.clone(), v.clone())),
                _ => return Err(Stop::Unsupported("a pair".into())),
            }
        }
        Ok(out)
    }

    /// What is added to a map: a pair, several, or another map.
    fn entries(&mut self, more: &V) -> Res<Vec<(V, V)>> {
        let more = self.look(more)?;
        let V::Ref(id) = &more else { return Err(Stop::Unsupported("a pair".into())) };
        match self.obj(*id).clone() {
            Obj::Map(all, _) => Ok(all),
            Obj::Tuple(pair) if pair.len() == 2 => Ok(vec![(pair[0].clone(), pair[1].clone())]),
            _ => self.pairs(&more),
        }
    }

    fn as_set(&mut self, items: Vec<V>, site: NodeId) -> Res<V> {
        let list = self.list(items)?;
        self.lib(F::TSet, Args::of(vec![list]), site)
    }

    /// `listOf(…)`, `require(…)`: the functions that need no import.
    pub(crate) fn kotlin_function(&mut self, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        Ok(Some(match (name, given.as_slice()) {
            ("listOf" | "mutableListOf" | "arrayListOf" | "arrayOf" | "intArrayOf" | "longArrayOf" | "doubleArrayOf" | "charArrayOf" | "booleanArrayOf" | "emptyList"
            | "emptyArray" | "sequenceOf" | "emptySequence", all) => self.list(all.to_vec())?,
            ("listOfNotNull", all) => {
                let mut kept = Vec::new();
                for x in all {
                    if !self.is_null(x)? {
                        kept.push(x.clone());
                    }
                }
                self.list(kept)?
            }
            ("setOf" | "mutableSetOf" | "hashSetOf" | "linkedSetOf" | "emptySet", all) => self.as_set(all.to_vec(), site)?,
            ("mapOf" | "mutableMapOf" | "hashMapOf" | "linkedMapOf" | "emptyMap", all) => {
                let list = self.list(all.to_vec())?;
                let pairs = self.pairs(&list)?;
                self.mapped(pairs, site)?
            }
            ("Pair", [a, b]) => self.pair(a.clone(), b.clone())?,
            ("Triple", [_, _, _]) => self.alloc(Obj::Tuple(given))?,
            ("List" | "MutableList" | "Array" | "IntArray" | "LongArray" | "DoubleArray" | "BooleanArray", [size, rest @ ..]) if rest.len() < 2 => {
                let V::Int(size) = self.look(size)? else { return Ok(None) };
                self.tick(size.clamp(0, 1 << 20) as u64)?;
                let mut out = Vec::new();
                for i in 0..size {
                    out.push(match (rest.first(), name) {
                        (Some(f), _) => self.call(f, Args::of(vec![V::Int(i)]))?,
                        (None, "BooleanArray") => V::Bool(false),
                        (None, "DoubleArray") => V::Float(0.0),
                        (None, "IntArray" | "LongArray") => V::Int(0),
                        _ => return Ok(None),
                    });
                }
                self.list(out)?
            }
            ("repeat", [times, f]) => {
                let V::Int(times) = self.look(times)? else { return Ok(None) };
                for i in 0..times {
                    self.tick(1)?;
                    self.call(f, Args::of(vec![V::Int(i)]))?;
                }
                V::Null
            }
            ("require" | "check", [ok, ..]) => {
                if !self.truthy(ok)? {
                    return self.thrown(if name == "require" { "IllegalArgumentException" } else { "IllegalStateException" });
                }
                V::Null
            }
            ("requireNotNull" | "checkNotNull", [x, ..]) => {
                if self.is_null(x)? {
                    return self.thrown(if name == "requireNotNull" { "IllegalArgumentException" } else { "IllegalStateException" });
                }
                x.clone()
            }
            ("error", [_]) => return self.thrown("IllegalStateException"),
            ("compareBy", [_]) => self.recipe("comparing", args)?,
            ("compareByDescending", [_]) => {
                let by = self.recipe("comparing", args)?;
                self.recipe("reversed", &Args::of(vec![by]))?
            }
            ("naturalOrder" | "reverseOrder", []) => self.recipe(name, args)?,
            _ => return Ok(None),
        }))
    }

    /// `x.name(…)` that every value has, null for some of them.
    pub(crate) fn kotlin_any(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        Ok(Some(match (name, args.pos.as_slice()) {
            ("let", [f]) => self.call(f, Args::of(vec![c.clone()]))?,
            ("also", [f]) => {
                self.call(f, Args::of(vec![c.clone()]))?;
                c.clone()
            }
            ("takeIf" | "takeUnless", [f]) => if self.holds(f, c)? == (name == "takeIf") { c.clone() } else { V::Null },
            ("to", [other]) => self.pair(c.clone(), other.clone())?,
            ("isNullOrEmpty", []) => {
                if self.is_null(c)? {
                    return Ok(Some(V::Bool(true)));
                }
                self.lib(F::IsEmpty, Args::of(vec![c.clone()]), site)?
            }
            ("isNullOrBlank", []) => match self.look(c)? {
                V::Null => V::Bool(true),
                V::Str(s) => V::Bool(s.trim().is_empty()),
                _ => return Ok(None),
            },
            // Empty of what: its type would say. What a map gives is a list.
            ("orEmpty", []) => match self.look(c)? {
                V::Null if self.is_read(site) => self.list(vec![])?,
                V::Null => return Err(Stop::Unsupported("orEmpty".into())),
                v => v,
            },
            ("toString", []) if self.is_null(c)? => V::str("null"),
            _ => return Ok(None),
        }))
    }

    /// `groups[key].orEmpty()`: is what the call is made on read in a map?
    fn is_read(&self, site: NodeId) -> bool {
        self.progs.iter().filter(|p| p.tree.nodes.len() > site as usize).any(|p| {
            let object = p.tree.child(site, Role::Callee).and_then(|c| p.tree.child(c, Role::Object));
            object.is_some_and(|o| p.tree.node(o).kind == Kind::Index)
        })
    }

    /// `x.first` of a pair, `xs.lastIndex`: what is read as a field.
    pub(crate) fn kotlin_field(&mut self, c: &V, name: &str) -> Res<Option<V>> {
        Ok(Some(match c {
            V::Str(s) => match name {
                "lastIndex" => V::Int(self.letters(s).len() as i128 - 1),
                "indices" => {
                    let size = self.letters(s).len() as i128;
                    self.alloc(Obj::Range(0, size, 1))?
                }
                "code" => self.lib(F::Ord, Args::of(vec![c.clone()]), 0)?,
                _ => return Ok(None),
            },
            V::Int(_) | V::Float(_) if name == "absoluteValue" => self.lib(F::Abs, Args::of(vec![c.clone()]), 0)?,
            V::Ref(id) => match (self.obj(*id).clone(), name) {
                (Obj::Tuple(all), "first" | "key") if all.len() > 1 => all[0].clone(),
                (Obj::Tuple(all), "second" | "value") if all.len() > 1 => all[1].clone(),
                (Obj::Tuple(all), "third") if all.len() > 2 => all[2].clone(),
                (Obj::List(all) | Obj::Set(all), "lastIndex") => V::Int(all.len() as i128 - 1),
                (Obj::List(all) | Obj::Set(all), "indices") => self.alloc(Obj::Range(0, all.len() as i128, 1))?,
                (Obj::Map(..), "keys") => self.lib(F::Keys, Args::of(vec![c.clone()]), 0)?,
                (Obj::Map(..), "values") => self.lib(F::Values, Args::of(vec![c.clone()]), 0)?,
                (Obj::Map(..), "entries") => self.lib(F::Items, Args::of(vec![c.clone()]), 0)?,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }

    /// `c.name(…)` on a value that is known.
    pub(crate) fn kotlin_method(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        match c {
            V::Str(s) => self.kotlin_text(c, &s.clone(), name, args, site),
            V::Int(_) | V::Float(_) => self.kotlin_number(c, name, args, site),
            V::Ref(id) => match self.obj(*id).clone() {
                Obj::List(all) => self.kotlin_items(c, all, false, name, args, site),
                Obj::Set(all) => self.kotlin_items(c, all, true, name, args, site),
                Obj::Range(from, to, by) if name == "step" => match args.pos.first().map(|v| self.look(v)).transpose()? {
                    Some(V::Int(step)) if step > 0 => self.alloc(Obj::Range(from, to, by.signum() * step)).map(Some),
                    _ => self.fail(Fail::Type),
                },
                Obj::Range(..) => {
                    let all = self.drain(c)?;
                    let list = self.list(all.clone())?;
                    self.kotlin_items(&list, all, false, name, args, site)
                }
                Obj::Map(..) => self.kotlin_map(c, name, args, site),
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn kotlin_number(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let f = match (name, args.pos.as_slice(), c) {
            ("toInt" | "toLong", [], V::Int(_)) => return Ok(Some(c.clone())),
            ("toInt" | "toLong", [], _) => F::Trunc,
            // Down to the last one, which is part of it.
            ("downTo", [end], V::Int(from)) => match self.look(end)? {
                V::Int(to) => return self.alloc(Obj::Range(*from, to - 1, -1)).map(Some),
                _ => return Ok(None),
            },
            ("inv", [], V::Int(i)) => return Ok(Some(V::Int(!i))),
            ("toDouble" | "toFloat", [], _) => F::TFloat,
            ("toString", [], _) => F::TStr,
            ("coerceAtLeast", [_], _) => F::Max,
            ("coerceAtMost", [_], _) => F::Min,
            ("coerceIn", [low, high], _) => {
                let v = self.lib(F::Max, Args::of(vec![c.clone(), low.clone()]), site)?;
                return self.lib(F::Min, Args::of(vec![v, high.clone()]), site).map(Some);
            }
            _ => return Ok(None),
        };
        self.lib(f, Args::of([vec![c.clone()], args.pos.clone()].concat()), site).map(Some)
    }

    fn kotlin_text(&mut self, c: &V, s: &str, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        let size = self.letters(s).len() as i128;
        let whole = given.iter().map(|v| self.look(v)).collect::<Res<Vec<V>>>()?;
        let part = |m: &mut Self, from: i128, to: i128| m.slice(c, &V::Int(from), &V::Int(to), &V::Null).map(Some);
        let f = match (name, whole.as_slice()) {
            ("lowercase", []) => F::Lower,
            ("uppercase", []) => F::Upper,
            ("isNotEmpty", []) => return Ok(Some(V::Bool(!s.is_empty()))),
            ("isNotBlank", []) => return Ok(Some(V::Bool(!s.trim().is_empty()))),
            ("isDigit", []) => F::IsDigit,
            ("isLetter", []) => F::IsAlpha,
            ("isLetterOrDigit", []) => F::IsAlnum,
            ("isWhitespace", []) => F::IsSpace,
            ("isUpperCase", []) => F::IsUpper,
            ("isLowerCase", []) => F::IsLower,
            ("uppercaseChar", []) => F::Upper,
            ("lowercaseChar", []) => F::Lower,
            ("toInt" | "toLong" | "digitToInt" | "toIntOrNull" | "toLongOrNull" | "toDouble" | "toDoubleOrNull", []) => {
                let double = name.starts_with("toDouble");
                let out = if !double && (s.trim() != s || s.contains('_')) { self.fail(Fail::Value) } else { self.lib(if double { F::TFloat } else { F::TInt }, Args::of(vec![c.clone()]), site) };
                return match out {
                    Err(Stop::Raise(_)) if name.ends_with("OrNull") => Ok(Some(V::Null)),
                    out => out.map(Some),
                };
            }
            ("toList" | "toMutableList" | "asIterable" | "asSequence", []) => F::Chars,
            ("get", [V::Int(_)]) => return self.index(c, &given[0]).map(Some),
            ("getOrNull", [V::Int(i)]) => return if (0..size).contains(i) { self.index(c, &given[0]).map(Some) } else { Ok(Some(V::Null)) },
            ("take", [V::Int(n)]) if *n >= 0 => return part(self, 0, size.min(*n)),
            ("drop", [V::Int(n)]) if *n >= 0 => return part(self, size.min(*n), size),
            ("takeLast", [V::Int(n)]) if *n >= 0 => return part(self, size - size.min(*n), size),
            ("dropLast", [V::Int(n)]) if *n >= 0 => return part(self, 0, size - size.min(*n)),
            ("removePrefix", [V::Str(_)]) => F::RemovePrefix,
            ("removeSuffix", [V::Str(_)]) => F::RemoveSuffix,
            ("substringBefore" | "substringAfter" | "substringBeforeLast" | "substringAfterLast", [V::Str(mark), rest @ ..]) if rest.len() < 2 => {
                let at = if name.ends_with("Last") { s.rfind(&**mark) } else { s.find(&**mark) };
                let out = match (at, rest) {
                    (None, [V::Str(other)]) => other.to_string(),
                    (None, _) => s.to_owned(),
                    (Some(at), _) if name.starts_with("substringBefore") => s[..at].to_owned(),
                    (Some(at), _) => s[at + mark.len()..].to_owned(),
                };
                return self.string(out).map(Some);
            }
            // The empty texts at the end are given, and the mark is no pattern.
            ("split", [V::Str(mark)]) if !mark.is_empty() && args.named.is_empty() => {
                let parts = s.split(&**mark).map(V::str).collect();
                return self.list(parts).map(Some);
            }
            ("split", _) => return self.unknown_text(c, name, args, site),
            ("replace", [V::Str(_), V::Str(_)]) if args.named.is_empty() => F::Replace,
            ("replace" | "replaceFirst", _) => return self.unknown_text(c, name, args, site),
            ("lines", []) => {
                let parts = s.replace("\r\n", "\n").replace('\r', "\n").split('\n').map(V::str).collect();
                return self.list(parts).map(Some);
            }
            ("plus", [_]) => return self.binary(Op::Add, c, &given[0]).map(Some),
            ("reversed", []) => {
                let letters: String = s.chars().rev().collect();
                return self.string(letters).map(Some);
            }
            ("format", _) => F::Printf,
            ("filter" | "filterNot", [_]) => {
                let mut kept = String::new();
                for letter in self.characters(c, site)? {
                    if self.holds(&given[0], &letter)? == (name == "filter") {
                        kept.push_str(&self.text(&letter)?);
                    }
                }
                return self.string(kept).map(Some);
            }
            ("map" | "mapIndexed" | "any" | "all" | "none" | "count" | "forEach" | "forEachIndexed" | "first" | "last" | "firstOrNull" | "lastOrNull" | "single"
            | "indexOfFirst" | "toSet" | "groupBy" | "associateWith" | "sumOf" | "fold" | "distinct" | "chunked" | "withIndex", _) => {
                let all = self.characters(c, site)?;
                let list = self.list(all.clone())?;
                if matches!(name, "chunked") {
                    return Err(Stop::Unsupported("chunks of a text".into()));
                }
                return self.kotlin_items(&list, all, false, name, args, site);
            }
            _ => return Ok(None),
        };
        self.lib(f, Args::of([vec![c.clone()], given].concat()), site).map(Some)
    }

    fn characters(&mut self, c: &V, site: NodeId) -> Res<Vec<V>> {
        let all = self.lib(F::Chars, Args::of(vec![c.clone()]), site)?;
        self.drain(&all)
    }

    fn unknown_text(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let callee = self.global(&format!("String.{name}"));
        let args = Args { pos: [vec![c.clone()], args.pos.clone()].concat(), named: args.named.clone() };
        self.ask(callee, args, false, site).map(Some)
    }

    /// `joinToString(", ", prefix = "[") { it.name }`
    fn joined_text(&mut self, all: Vec<V>, args: &Args) -> Res<V> {
        let names = ["separator", "prefix", "postfix", "limit", "truncated", "transform"];
        let mut given: Vec<Option<V>> = vec![None; names.len()];
        for (i, v) in args.pos.iter().enumerate() {
            // The block after the parentheses is the last one.
            let block = i + 1 == args.pos.len() && matches!(v, V::Ref(id) if matches!(self.obj(*id), Obj::Closure(_) | Obj::Bound(..) | Obj::Partial(..)));
            if let Some(place) = given.get_mut(if block { 5 } else { i }) {
                *place = Some(v.clone());
            }
        }
        for (name, v) in &args.named {
            let name = self.names.text(*name);
            match names.iter().position(|n| **n == *name) {
                Some(i) => given[i] = Some(v.clone()),
                None => return self.fail(Fail::Type),
            }
        }
        if given[3].is_some() {
            return Err(Stop::Unsupported("joinToString with a limit".into()));
        }
        let mut said = |m: &mut Self, i: usize, other: &str| given[i].take().map_or(Ok(other.to_owned()), |v| m.text(&v));
        let (sep, before, after) = (said(self, 0, ", ")?, said(self, 1, "")?, said(self, 2, "")?);
        let mut parts = Vec::new();
        for x in all {
            let x = match &given[5] {
                Some(f) => self.call(f, Args::of(vec![x]))?,
                None => x,
            };
            parts.push(self.text(&x)?);
        }
        self.string(format!("{before}{}{after}", parts.join(&sep)))
    }

    fn kotlin_items(&mut self, c: &V, all: Vec<V>, set: bool, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        let size = all.len();
        let count = |m: &mut Self, v: &V| m.look(v).map(|v| if let V::Int(n) = v { usize::try_from(n).ok() } else { None });
        let kept = |m: &mut Self, f: &V, keep: bool| -> Res<Vec<V>> {
            let mut out = Vec::new();
            for x in &all {
                if m.holds(f, x)? == keep {
                    out.push(x.clone());
                }
            }
            Ok(out)
        };
        let each = |m: &mut Self, f: &V| -> Res<Vec<V>> { all.iter().map(|x| m.call(f, Args::of(vec![x.clone()]))).collect() };
        let some = |v: Option<V>, null: bool, m: &mut Self| match v {
            Some(v) => Ok(Some(v)),
            None if null => Ok(Some(V::Null)),
            None => m.fail(Fail::Key),
        };
        let list = |m: &mut Self, items: Vec<V>| m.list(items).map(Some);
        let null = name.ends_with("OrNull");
        match (name, given.as_slice()) {
            ("isNotEmpty", []) => Ok(Some(V::Bool(size > 0))),
            ("any", []) => Ok(Some(V::Bool(size > 0))),
            ("none", []) => Ok(Some(V::Bool(size == 0))),
            ("any" | "none", [f]) => {
                for x in &all {
                    if self.holds(f, x)? {
                        return Ok(Some(V::Bool(name == "any")));
                    }
                }
                Ok(Some(V::Bool(name == "none")))
            }
            ("all", [f]) => {
                for x in &all {
                    if !self.holds(f, x)? {
                        return Ok(Some(V::Bool(false)));
                    }
                }
                Ok(Some(V::Bool(true)))
            }
            ("count", []) => Ok(Some(V::Int(size as i128))),
            ("count", [f]) => kept(self, f, true).map(|k| Some(V::Int(k.len() as i128))),
            ("map", [f]) => {
                let out = each(self, f)?;
                list(self, out)
            }
            ("mapNotNull", [f]) => {
                let mut out = Vec::new();
                for x in each(self, f)? {
                    if !self.is_null(&x)? {
                        out.push(x);
                    }
                }
                list(self, out)
            }
            ("flatMap", [f]) => {
                let mut out = Vec::new();
                for x in each(self, f)? {
                    out.extend(self.drain(&x)?);
                }
                list(self, out)
            }
            ("flatten", []) => {
                let mut out = Vec::new();
                for x in &all {
                    out.extend(self.drain(x)?);
                }
                list(self, out)
            }
            ("mapIndexed" | "forEachIndexed" | "filterIndexed", [f]) => {
                let mut out = Vec::new();
                for (i, x) in all.iter().enumerate() {
                    let v = self.call(f, Args::of(vec![V::Int(i as i128), x.clone()]))?;
                    if name != "filterIndexed" {
                        out.push(v);
                    } else if self.truthy(&v)? {
                        out.push(x.clone());
                    }
                }
                if name == "forEachIndexed" { Ok(Some(V::Null)) } else { list(self, out) }
            }
            ("withIndex", []) => {
                let mut out = Vec::new();
                for (i, x) in all.iter().enumerate() {
                    out.push(self.pair(V::Int(i as i128), x.clone())?);
                }
                list(self, out)
            }
            ("forEach", [f]) => each(self, f).map(|_| Some(V::Null)),
            ("onEach", [f]) => each(self, f).map(|_| Some(c.clone())),
            ("filter" | "filterNot", [f]) => {
                let out = kept(self, f, name == "filter")?;
                list(self, out)
            }
            ("filterNotNull", []) => {
                let mut out = Vec::new();
                for x in &all {
                    if !self.is_null(x)? {
                        out.push(x.clone());
                    }
                }
                list(self, out)
            }
            ("partition", [f]) => {
                let (yes, no) = (kept(self, f, true)?, kept(self, f, false)?);
                let (yes, no) = (self.list(yes)?, self.list(no)?);
                self.pair(yes, no).map(Some)
            }
            ("first" | "firstOrNull", []) => some(all.first().cloned(), null, self),
            ("last" | "lastOrNull", []) => some(all.last().cloned(), null, self),
            ("first" | "firstOrNull" | "find", [f]) => {
                for x in &all {
                    if self.holds(f, x)? {
                        return Ok(Some(x.clone()));
                    }
                }
                some(None, null || name == "find", self)
            }
            ("last" | "lastOrNull" | "findLast", [f]) => {
                let found = kept(self, f, true)?.pop();
                some(found, null || name == "findLast", self)
            }
            ("single", []) => match all.as_slice() {
                [one] => Ok(Some(one.clone())),
                [] => self.fail(Fail::Key),
                _ => self.thrown("IllegalArgumentException"),
            },
            ("singleOrNull", []) => Ok(Some(if size == 1 { all[0].clone() } else { V::Null })),
            ("indexOfFirst" | "indexOfLast", [f]) => {
                let mut at = -1;
                for (i, x) in all.iter().enumerate() {
                    if self.holds(f, x)? {
                        at = i as i128;
                        if name == "indexOfFirst" {
                            break;
                        }
                    }
                }
                Ok(Some(V::Int(at)))
            }
            ("getOrNull" | "elementAtOrNull", [i]) => match count(self, i)? {
                Some(i) if i < size => Ok(Some(all[i].clone())),
                _ => Ok(Some(V::Null)),
            },
            ("getOrElse", [i, f]) => match count(self, i)? {
                Some(n) if n < size => Ok(Some(all[n].clone())),
                _ => self.call(f, Args::of(vec![i.clone()])).map(Some),
            },
            ("take" | "drop" | "takeLast" | "dropLast" | "chunked", [n]) => {
                let Some(n) = count(self, n)?.filter(|n| *n > 0 || name != "chunked") else { return self.thrown("IllegalArgumentException") };
                if name == "chunked" {
                    let mut out = Vec::new();
                    for part in all.chunks(n) {
                        out.push(self.list(part.to_vec())?);
                    }
                    return list(self, out);
                }
                let n = n.min(size);
                let part = match name {
                    "take" => &all[..n],
                    "drop" => &all[n..],
                    "takeLast" => &all[size - n..],
                    _ => &all[..size - n],
                };
                list(self, part.to_vec())
            }
            ("takeWhile" | "dropWhile", [f]) => {
                let mut n = 0;
                while n < size && self.holds(f, &all[n])? {
                    n += 1;
                }
                list(self, if name == "takeWhile" { all[..n].to_vec() } else { all[n..].to_vec() })
            }
            ("sum", []) => self.jvm_list(c, vec![], F::Sum, site),
            ("sumOf" | "maxOf" | "minOf" | "maxOfOrNull" | "minOfOrNull", [f]) => {
                let values = each(self, f)?;
                if values.is_empty() && name != "sumOf" {
                    return some(None, null, self);
                }
                let f = if name == "sumOf" { F::Sum } else if name.starts_with("max") { F::Max } else { F::Min };
                let values = self.list(values)?;
                self.lib(f, Args::of(vec![values]), site).map(Some)
            }
            ("max" | "min" | "maxOrNull" | "minOrNull", []) if size == 0 => some(None, null, self),
            ("max" | "maxOrNull", []) => self.jvm_list(c, vec![], F::Max, site),
            ("min" | "minOrNull", []) => self.jvm_list(c, vec![], F::Min, site),
            ("maxBy" | "minBy" | "maxByOrNull" | "minByOrNull", [f]) => {
                let keys = each(self, f)?;
                let want = if name.starts_with("max") { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less };
                let mut best = 0;
                for i in 1..size {
                    if self.order(&keys[i], &keys[best])? == Some(want) {
                        best = i;
                    }
                }
                some(all.get(best).cloned(), null, self)
            }
            ("fold", [first, f]) => {
                let mut so_far = first.clone();
                for x in &all {
                    so_far = self.call(f, Args::of(vec![so_far, x.clone()]))?;
                }
                Ok(Some(so_far))
            }
            ("joinToString", _) => self.joined_text(all, args).map(Some),
            ("sorted", []) => self.jvm_list(c, vec![], F::Sorted, site),
            ("sortedDescending" | "sortDescending", []) => {
                let order = self.recipe("reverseOrder", &Args::default())?;
                self.arranged(c, name, &order, site)
            }
            ("sortedBy" | "sortBy" | "sortedByDescending" | "sortByDescending", [_]) => {
                let mut order = self.recipe("comparing", args)?;
                if name.ends_with("Descending") {
                    order = self.recipe("reversed", &Args::of(vec![order]))?;
                }
                self.arranged(c, name, &order, site)
            }
            ("sortedWith" | "sortWith", [order]) => self.arranged(c, name, &order.clone(), site),
            ("reversed" | "asReversed", []) => list(self, all.into_iter().rev().collect()),
            ("toList" | "toMutableList" | "toTypedArray" | "toIntArray" | "asSequence" | "asIterable" | "asList", []) => list(self, all),
            ("toSet" | "toMutableSet" | "toHashSet", []) => self.as_set(all, site).map(Some),
            ("distinct", []) => self.jvm_list(c, vec![], F::Uniq, site),
            ("groupBy", [f]) => self.jvm_list(c, vec![f.clone()], F::GroupByMap, site),
            ("associateBy", [f]) => {
                let keys = each(self, f)?;
                self.mapped(keys.into_iter().zip(all).collect(), site).map(Some)
            }
            ("associateWith", [f]) => {
                let values = each(self, f)?;
                self.mapped(all.into_iter().zip(values).collect(), site).map(Some)
            }
            ("associate", [f]) => {
                let pairs = each(self, f)?;
                let pairs = self.list(pairs)?;
                let pairs = self.pairs(&pairs)?;
                self.mapped(pairs, site).map(Some)
            }
            ("toMap", []) => {
                let pairs = self.pairs(c)?;
                self.mapped(pairs, site).map(Some)
            }
            ("zip", [other]) => {
                let mut out = Vec::new();
                for (a, b) in all.into_iter().zip(self.drain(other)?) {
                    out.push(self.pair(a, b)?);
                }
                list(self, out)
            }
            ("plus" | "minus" | "union" | "intersect" | "subtract", [other]) => self.combined(all, set, name, other, site).map(Some),
            // An element, where Java takes a place.
            ("remove", [x]) => {
                let mut left = Vec::new();
                let mut gone = false;
                for item in all {
                    if !gone && self.eq(&item, x)? {
                        gone = true;
                    } else {
                        left.push(item);
                    }
                }
                self.rewrite(c, left, set);
                Ok(Some(V::Bool(gone)))
            }
            ("removeAt", [i]) if !set => match count(self, i)? {
                Some(i) if i < size => {
                    let mut left = all;
                    let gone = left.remove(i);
                    self.rewrite(c, left, set);
                    Ok(Some(gone))
                }
                _ => self.fail(Fail::Index),
            },
            ("removeFirst" | "removeLast" | "removeFirstOrNull" | "removeLastOrNull", []) if !set => {
                if size == 0 {
                    return some(None, null, self);
                }
                let mut left = all;
                let gone = left.remove(if name.starts_with("removeFirst") { 0 } else { size - 1 });
                self.rewrite(c, left, set);
                Ok(Some(gone))
            }
            ("removeAll" | "retainAll", [f]) => {
                let callable = matches!(f, V::Ref(id) if matches!(self.obj(*id), Obj::Closure(_)));
                let mut left = Vec::new();
                let others = if callable { Vec::new() } else { self.drain(f)? };
                for x in all {
                    let hit = if callable { self.holds(f, &x)? } else { self.has(&others, &x)? };
                    if hit == (name == "retainAll") {
                        left.push(x);
                    }
                }
                let changed = left.len() != size;
                self.rewrite(c, left, set);
                Ok(Some(V::Bool(changed)))
            }
            _ => Ok(None),
        }
    }

    fn rewrite(&mut self, c: &V, items: Vec<V>, set: bool) {
        if let V::Ref(id) = c {
            *self.touch(*id) = if set { Obj::Set(items) } else { Obj::List(items) };
        }
    }

    /// Sorted by an order: a new list, or this one for `sortBy`.
    fn arranged(&mut self, c: &V, name: &str, order: &V, site: NodeId) -> Res<Option<V>> {
        let Some(sorted) = self.in_order(c, Some(order), site)? else { return Ok(None) };
        if name.starts_with("sorted") {
            return Ok(Some(sorted));
        }
        let items = self.drain(&sorted)?;
        self.rewrite(c, items, false);
        Ok(Some(V::Null))
    }

    /// `xs + y`, `xs - ys`, `a union b`.
    fn combined(&mut self, all: Vec<V>, set: bool, name: &str, other: &V, site: NodeId) -> Res<V> {
        let c = self.look(other)?;
        let many = matches!(&c, V::Ref(id) if matches!(self.obj(*id), Obj::List(_) | Obj::Set(_) | Obj::Range(..)));
        let others = if many { self.drain(&c)? } else { vec![other.clone()] };
        if matches!(name, "plus" | "union") {
            let items = [all, others].concat();
            return if set || name == "union" { self.as_set(items, site) } else { self.list(items) };
        }
        let mut left: Vec<V> = Vec::new();
        let mut gone = false;
        for x in all {
            let hit = self.has(&others, &x)?;
            // One value goes once, those of a list go everywhere.
            let keep = if name == "intersect" { hit } else { !hit || !many && gone };
            gone |= hit;
            if keep {
                left.push(x);
            }
        }
        if set || matches!(name, "intersect" | "subtract") { self.as_set(left, site) } else { self.list(left) }
    }

    /// `+` and `-` between lists, sets and maps.
    pub(crate) fn kotlin_operator(&mut self, op: Op, a: &V, b: &V) -> Res<Option<V>> {
        let V::Ref(id) = a else { return Ok(None) };
        let (all, set) = match self.obj(*id).clone() {
            Obj::List(all) => (all, false),
            Obj::Set(all) => (all, true),
            Obj::Map(mut all, _) if op == Op::Add => {
                all.extend(self.entries(b)?);
                return self.mapped(all, 0).map(Some);
            }
            Obj::Map(..) => return Err(Stop::Unsupported("- on a map".into())),
            _ => return Ok(None),
        };
        match op {
            Op::Add => self.combined(all, set, "plus", b, 0).map(Some),
            Op::Sub => self.combined(all, set, "minus", b, 0).map(Some),
            _ => Ok(None),
        }
    }

    /// `xs += x` on a collection: the list itself grows for a `val`, a `var` gets
    /// another one, and `false` is said.
    pub(crate) fn kotlin_grows(&mut self, tree: &Tree, func: NodeId, target: NodeId, op: Op, c: &V, more: &V, site: NodeId) -> Res<bool> {
        let name = tree.name(target);
        let held = |id: NodeId| {
            let node = tree.node(id);
            match node.kind {
                Kind::Let if tree.with_role(id, Role::Target).any(|t| tree.name(t) == name) => Some(node.is(flag::VALUED)),
                Kind::Param if tree.name(id) == name => (!node.is(flag::HELD)).then_some(true),
                _ => None,
            }
        };
        let near: Vec<bool> = tree.subtree(func).filter_map(held).collect();
        let all = if near.is_empty() { tree.subtree(0).filter_map(held).collect() } else { near };
        let itself = match all.first() {
            Some(first) if all.iter().all(|h| h == first) => *first,
            _ => return Err(Stop::Unsupported("+= on a collection".into())),
        };
        if !itself {
            return Ok(false);
        }
        if op == Op::Add && matches!(c, V::Ref(id) if matches!(self.obj(*id), Obj::Map(..))) {
            for (k, v) in self.entries(more)? {
                self.lib(F::SetKey, Args::of(vec![c.clone(), k, v]), site)?;
            }
            return Ok(true);
        }
        let other = self.look(more)?;
        let many = matches!(&other, V::Ref(id) if matches!(self.obj(*id), Obj::List(_) | Obj::Set(_) | Obj::Range(..)));
        let list = matches!(c, V::Ref(id) if matches!(self.obj(*id), Obj::List(_)));
        let set = matches!(c, V::Ref(id) if matches!(self.obj(*id), Obj::Set(_)));
        let f = match (op, many) {
            (Op::Add, true) if list => F::Extend,
            (Op::Add, false) if list => F::Push,
            (Op::Add, true) if set => F::Update,
            (Op::Add, false) if set => F::Add,
            _ => return Err(Stop::Unsupported("+= on a collection".into())),
        };
        self.lib(f, Args::of(vec![c.clone(), more.clone()]), site).map(|_| true)
    }

    fn kotlin_map(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        let items = self.lib(F::Items, Args::of(vec![c.clone()]), site)?;
        let found = |m: &mut Self, key: &V| -> Res<Option<V>> {
            let has = m.lib(F::Has, Args::of(vec![c.clone(), key.clone()]), site)?;
            if !m.truthy(&has)? {
                return Ok(None);
            }
            m.lib(F::Get, Args::of(vec![c.clone(), key.clone()]), site).map(Some)
        };
        match (name, given.as_slice()) {
            ("isNotEmpty", []) => {
                let all = self.drain(&items)?;
                Ok(Some(V::Bool(!all.is_empty())))
            }
            ("get", [key]) => Ok(Some(found(self, key)?.unwrap_or(V::Null))),
            ("getValue", [key]) => match found(self, key)? {
                Some(v) => Ok(Some(v)),
                None => self.fail(Fail::Key),
            },
            ("getOrElse" | "getOrPut", [key, f]) => {
                if let Some(v) = found(self, key)? {
                    if !self.is_null(&v)? {
                        return Ok(Some(v));
                    }
                }
                let new = self.call(f, Args::default())?;
                if name == "getOrPut" {
                    self.lib(F::SetKey, Args::of(vec![c.clone(), key.clone(), new.clone()]), site)?;
                }
                Ok(Some(new))
            }
            ("toMap" | "toMutableMap", []) => {
                let pairs = self.pairs(&items)?;
                self.mapped(pairs, site).map(Some)
            }
            ("mapValues" | "mapKeys", [f]) => {
                let mut out = Vec::new();
                for (pair, (k, v)) in self.drain(&items)?.into_iter().zip(self.pairs(&items)?) {
                    let new = self.call(f, Args::of(vec![pair]))?;
                    out.push(if name == "mapValues" { (k, new) } else { (new, v) });
                }
                self.mapped(out, site).map(Some)
            }
            ("filter" | "filterNot" | "filterKeys" | "filterValues", [f]) => {
                let mut out = Vec::new();
                for (pair, (k, v)) in self.drain(&items)?.into_iter().zip(self.pairs(&items)?) {
                    let asked = match name {
                        "filterKeys" => &k,
                        "filterValues" => &v,
                        _ => &pair,
                    };
                    if self.holds(f, asked)? == (name != "filterNot") {
                        out.push((k, v));
                    }
                }
                self.mapped(out, site).map(Some)
            }
            ("forEach", [V::Ref(f)]) => {
                // `{ key, value -> … }` is the one of Java.
                let two = match self.obj(*f) {
                    Obj::Closure(f) => self.progs[f.prog as usize].tree.with_role(f.node, Role::Param).count() == 2,
                    _ => false,
                };
                if two {
                    return Ok(None);
                }
                let all = self.drain(&items)?;
                self.kotlin_items(&items, all, false, name, args, site)
            }
            ("map" | "mapNotNull" | "flatMap" | "any" | "all" | "none" | "count" | "sumOf" | "maxByOrNull" | "minByOrNull" | "maxBy" | "minBy" | "toList" | "joinToString"
            | "firstNotNullOf" | "asSequence", _) => {
                let all = self.drain(&items)?;
                let list = self.list(all.clone())?;
                self.kotlin_items(&list, all, false, name, args, site)
            }
            _ => Ok(None),
        }
    }
}
