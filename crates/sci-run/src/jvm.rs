//! What Java and Kotlin call the common operations, where the name is their own
//! or means something else elsewhere.
use crate::interp::{Args, Frame, M};
use crate::library::F;
use crate::rules::Fail;
use crate::value::{Name, Obj, Res, Stop, V};
use sci_uast::{flag, Kind, Lang, NodeId, Op};

/// How a text is cut and joined by `split` or `replaceAll`: a pattern made of
/// plain letters is that text.
fn plain(pattern: &str) -> bool {
    !pattern.contains(['\\', '[', ']', '(', ')', '{', '}', '.', '*', '+', '?', '^', '$', '|'])
}

pub(crate) fn is(lang: Lang) -> bool {
    matches!(lang, Lang::Java | Lang::Kotlin)
}

/// `java.util.ArrayList` is `ArrayList`, `kotlin.math.max` is `max`.
pub(crate) fn short(name: &str) -> &str {
    let mut at = 0;
    for part in name.split('.') {
        if part.starts_with(char::is_uppercase) || at + part.len() >= name.len() {
            return &name[at..];
        }
        at += part.len() + 1;
    }
    name
}

/// Free functions, static methods and constructors that take what the common
/// operation takes.
pub(crate) fn function(lang: Lang, name: &str) -> Option<F> {
    let kotlin = lang != Lang::Java;
    Some(match short(name) {
        "Math.abs" => F::Abs,
        "Math.max" | "Integer.max" | "Long.max" | "Double.max" => F::Max,
        "Math.min" | "Integer.min" | "Long.min" | "Double.min" => F::Min,
        "Math.floor" => F::Floor,
        "Math.ceil" => F::Ceil,
        "Math.sqrt" => F::Sqrt,
        "Math.pow" => F::Pow,
        "String.valueOf" | "Integer.toString" | "Long.toString" | "Double.toString" | "Boolean.toString" | "Objects.toString"
        | "Character.toString" => F::TStr,
        "Integer.sum" | "Long.sum" => F::OpAdd,
        "Collections.sort" | "Arrays.sort" => F::Sort,
        "Collections.reverse" => F::Reverse,
        "Collections.max" => F::Max,
        "Collections.min" => F::Min,
        "Collections.unmodifiableList" | "Collections.unmodifiableSet" | "Collections.unmodifiableMap"
        | "Collections.unmodifiableCollection" | "Optional.of" | "Optional.ofNullable" => F::Identity,
        "List.copyOf" | "Arrays.stream" => F::Collect,
        "Set.copyOf" => F::TSet,
        "Character.isDigit" => F::IsDigit,
        "Character.isLetter" => F::IsAlpha,
        "Character.isLetterOrDigit" => F::IsAlnum,
        "Character.isWhitespace" => F::IsSpace,
        "Character.isUpperCase" => F::IsUpper,
        "Character.isLowerCase" => F::IsLower,
        "Character.toUpperCase" => F::Upper,
        "Character.toLowerCase" => F::Lower,
        "abs" if kotlin => F::Abs,
        "max" | "maxOf" if kotlin => F::Max,
        "min" | "minOf" if kotlin => F::Min,
        "sqrt" if kotlin => F::Sqrt,
        "floor" if kotlin => F::Floor,
        "ceil" if kotlin => F::Ceil,
        _ => return None,
    })
}

impl M<'_> {
    /// `A::b`: a static method of `A`, or a method of its argument; that of `a` for `a::b`.
    pub(crate) fn referred(&mut self, fr: &mut Frame, object: NodeId, name: Name) -> Res<V> {
        let tree = self.progs[fr.prog as usize].tree;
        let (class, text) = (tree.name(object), self.names.text(name));
        if !matches!(tree.node(object).kind, Kind::Name | Kind::Type) || !class.starts_with(char::is_uppercase) {
            let v = self.eval(fr, object)?;
            return self.alloc(Obj::Bound(v, name));
        }
        if let Some(f) = function(tree.lang, &format!("{class}.{text}")) {
            return Ok(V::Lib(f));
        }
        let own = self.progs[fr.prog as usize].methods.get(&name).copied();
        if &*text == "new" || own.is_some_and(|f| tree.node(f).is(flag::STATIC)) || !self.library_class(class) && own.is_none() {
            let v = self.eval(fr, object)?;
            return self.attr(&v, name);
        }
        self.alloc(Obj::Partial(V::Lib(F::MethodCaller), vec![V::Str(text)], vec![]))
    }

    fn library_class(&self, name: &str) -> bool {
        matches!(name, "String" | "Object" | "Integer" | "Long" | "Double" | "List" | "Map" | "Set" | "Collection" | "CharSequence")
    }

    pub(crate) fn jvm_list(&mut self, c: &V, more: Vec<V>, f: F, site: NodeId) -> Res<Option<V>> {
        let mut pos = vec![c.clone()];
        pos.extend(more);
        self.lib(f, Args::of(pos), site).map(Some)
    }

    /// `equals` looks inside, where `==` compares addresses.
    pub(crate) fn jvm_equal(&mut self, a: &V, b: &V) -> Res<bool> {
        let before = std::mem::replace(&mut self.r.identity_eq, false);
        let out = self.eq(a, b);
        self.r.identity_eq = before;
        out
    }

    fn jvm_order(&mut self, a: &V, b: &V) -> Res<V> {
        Ok(V::Int(match self.order(a, b)? {
            Some(std::cmp::Ordering::Less) => -1,
            Some(std::cmp::Ordering::Greater) => 1,
            _ => 0,
        }))
    }

    fn text_of(&mut self, v: &V) -> Res<Option<std::rc::Rc<str>>> {
        Ok(match self.look(v)? {
            V::Str(s) => Some(s),
            _ => None,
        })
    }

    /// A collector or an order, known by its name until a list is given to it.
    pub(crate) fn recipe(&mut self, name: &str, args: &Args) -> Res<V> {
        let mut all = vec![V::str(&format!("<{name}>"))];
        all.extend(args.pos.iter().cloned());
        self.alloc(Obj::Tuple(all))
    }

    fn as_recipe(&self, v: &V) -> Option<(String, Vec<V>)> {
        let V::Ref(id) = v else { return None };
        let Obj::Tuple(all) = self.obj(*id) else { return None };
        let (V::Str(name), rest) = all.split_first()? else { return None };
        let name = name.strip_prefix('<')?.strip_suffix('>')?;
        Some((name.to_owned(), rest.to_vec()))
    }

    /// Sorted by an order: a function of two values, or a recipe.
    pub(crate) fn in_order(&mut self, list: &V, by: Option<&V>, site: NodeId) -> Res<Option<V>> {
        let Some(by) = by.filter(|b| !b.is_null()) else { return self.jvm_list(list, vec![], F::Sorted, site) };
        let (mut by, mut reverse) = (by.clone(), false);
        while let Some((name, parts)) = self.as_recipe(&by) {
            match (name.as_str(), parts.first()) {
                ("naturalOrder" | "reverseOrder", None) => {
                    reverse ^= name == "reverseOrder";
                    let named = vec![(self.names.id("reverse"), V::Bool(reverse))];
                    return self.lib(F::Sorted, Args { pos: vec![list.clone()], named }, site).map(Some);
                }
                ("reversed" | "reverseOrder", Some(inner)) => {
                    reverse = !reverse;
                    by = inner.clone();
                }
                ("comparing", Some(key)) if parts.len() == 1 => {
                    let named = vec![(self.names.id("reverse"), V::Bool(reverse))];
                    return self.lib(F::SortBy, Args { pos: vec![list.clone(), key.clone()], named }, site).map(Some);
                }
                _ => return Err(Stop::Unsupported("an order".into())),
            }
        }
        if reverse {
            return Err(Stop::Unsupported("an order".into()));
        }
        self.jvm_list(list, vec![by], F::Sorted, site)
    }

    fn replaced(&mut self, c: &V, with: &V) -> Res<()> {
        let items = self.drain(with)?;
        if let V::Ref(id) = c {
            *self.touch(*id) = Obj::List(items);
        }
        Ok(())
    }

    /// `f(…)`, `C.f(…)`, `new C(…)` that take more than the common operation.
    pub(crate) fn jvm_function(&mut self, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let (first, count) = (args.pos.first().cloned(), args.pos.len());
        let null = || V::Null;
        if self.r.lang == Lang::Kotlin {
            if let Some(v) = self.kotlin_function(short(name), args, site)? {
                return Ok(Some(v));
            }
        }
        Ok(Some(match (short(name), first) {
            ("StringBuilder" | "StringBuffer", first) => {
                let text = match first.map(|v| self.text_of(&v)).transpose()?.flatten() {
                    Some(s) => V::Str(s),
                    _ => V::str(""),
                };
                let class = self.global("StringBuilder");
                let field = self.names.id("<text>");
                self.alloc(Obj::Object(Some(V::Sym(class)), vec![(field, text)]))?
            }
            ("ArrayList" | "LinkedList" | "ArrayDeque" | "Vector" | "CopyOnWriteArrayList" | "Stack", first) => match first {
                Some(from) if !matches!(self.look(&from)?, V::Int(_)) => self.lib(F::Collect, Args::of(vec![from]), site)?,
                _ => self.list(vec![])?,
            },
            ("HashSet" | "LinkedHashSet", first) => match first {
                Some(from) if !matches!(self.look(&from)?, V::Int(_)) => self.lib(F::TSet, Args::of(vec![from]), site)?,
                _ => self.alloc(Obj::Set(vec![]))?,
            },
            ("HashMap" | "LinkedHashMap" | "ConcurrentHashMap", first) => match first {
                Some(from) if !matches!(self.look(&from)?, V::Int(_)) => self.lib(F::Collect, Args::of(vec![from]), site)?,
                _ => self.alloc(Obj::Map(vec![], None))?,
            },
            // One array is the values themselves.
            ("Arrays.asList" | "Stream.of" | "List.of" | "Set.of" | "IntStream.of", first) => {
                let one = match &first {
                    Some(v) if count == 1 => match self.look(v)? {
                        V::Ref(id) => matches!(self.obj(id), Obj::List(_)) && short(name) != "Set.of" && short(name) != "List.of",
                        _ => false,
                    },
                    _ => false,
                };
                let items = if one { self.drain(&args.pos[0])? } else { args.pos.clone() };
                let list = self.list(items)?;
                if short(name) == "Set.of" { self.lib(F::TSet, Args::of(vec![list]), site)? } else { list }
            }
            ("Map.of", _) if count % 2 == 0 => {
                let map = self.alloc(Obj::Map(vec![], None))?;
                for pair in args.pos.chunks(2) {
                    self.lib(F::SetKey, Args::of(vec![map.clone(), pair[0].clone(), pair[1].clone()]), site)?;
                }
                map
            }
            ("Collections.emptyList" | "Stream.empty", None) => self.list(vec![])?,
            ("Collections.emptySet", None) => self.alloc(Obj::Set(vec![]))?,
            ("Collections.emptyMap", None) => self.alloc(Obj::Map(vec![], None))?,
            ("Collections.singletonList" | "Collections.singleton", Some(one)) => self.list(vec![one])?,
            ("Optional.empty", None) => null(),
            ("Objects.equals", Some(a)) if count == 2 => V::Bool(self.jvm_equal(&a, &args.pos[1])?),
            ("Objects.isNull", Some(a)) => self.lib(F::IsNull, Args::of(vec![a]), site)?,
            ("Objects.nonNull", Some(a)) => self.lib(F::NotNull, Args::of(vec![a]), site)?,
            ("Objects.requireNonNull", Some(a)) => {
                let missing = self.lib(F::IsNull, Args::of(vec![a.clone()]), site)?;
                if self.truthy(&missing)? {
                    return self.fail(Fail::Null);
                }
                a
            }
            ("Objects.requireNonNullElse", Some(a)) if count == 2 => self.lib(F::OrElse, Args::of(vec![a, args.pos[1].clone()]), site)?,
            ("Integer.parseInt" | "Integer.valueOf" | "Long.parseLong" | "Long.valueOf", Some(a)) => {
                // No blank is allowed around it.
                if self.text_of(&a)?.is_some_and(|s| s.trim() != &*s || s.contains('_')) {
                    return self.fail(Fail::Value);
                }
                self.lib(F::TInt, args.clone(), site)?
            }
            ("Double.parseDouble" | "Double.valueOf", Some(_)) => self.lib(F::TFloat, args.clone(), site)?,
            ("Integer.compare" | "Long.compare" | "Double.compare" | "Boolean.compare" | "Character.compare", Some(a)) if count == 2 => {
                self.jvm_order(&a, &args.pos[1])?
            }
            ("Math.round", Some(a)) => match { let half = self.arith_half(&a)?; self.lib(F::Floor, Args::of(vec![half]), site)? } {
                V::Float(f) => V::Int(f as i128),
                v => v,
            },
            ("Math.floorMod" | "Math.floorDiv", Some(a)) if count == 2 => match (self.look(&a)?, self.look(&args.pos[1])?) {
                (V::Int(_), V::Int(0)) => return self.fail(Fail::Zero),
                (V::Int(a), V::Int(b)) => {
                    let r = ((a % b) + b) % b;
                    V::Int(if short(name) == "Math.floorMod" { r } else { (a - r) / b })
                }
                _ => return Ok(None),
            },
            ("String.join", Some(sep)) => {
                let one = count == 2 && self.text_of(&args.pos[1])?.is_none();
                let items = if one { args.pos[1].clone() } else { self.list(args.pos[1..].to_vec())? };
                self.lib(F::Join, Args::of(vec![sep, items]), site)?
            }
            ("String.format", Some(_)) => self.lib(F::Printf, args.clone(), site)?,
            ("IntStream.range" | "IntStream.rangeClosed" | "LongStream.range", Some(a)) if count == 2 => {
                let (V::Int(a), V::Int(b)) = (self.look(&a)?, self.look(&args.pos[1])?) else { return Ok(None) };
                let b = if name.ends_with("Closed") { b + 1 } else { b };
                self.tick((b - a).clamp(0, 1 << 20) as u64)?;
                self.list((a..b).map(V::Int).collect())?
            }
            ("Arrays.toString", Some(a)) => self.bracketed(&a)?,
            ("Arrays.copyOfRange", Some(_)) if count == 3 => self.lib(F::SliceOf, args.clone(), site)?,
            ("Arrays.equals", Some(a)) if count == 2 => V::Bool(self.jvm_equal(&a, &args.pos[1])?),
            ("Comparator.comparing" | "Comparator.comparingInt" | "Comparator.comparingLong" | "Comparator.comparingDouble", Some(_)) => {
                self.recipe("comparing", args)?
            }
            ("Comparator.naturalOrder", None) => self.recipe("naturalOrder", args)?,
            ("Comparator.reverseOrder" | "Collections.reverseOrder", _) => self.recipe("reverseOrder", args)?,
            (name, _) => match name.strip_prefix("Collectors.") {
                Some(what) => self.recipe(what, args)?,
                None => return Ok(None),
            },
        }))
    }

    fn arith_half(&mut self, a: &V) -> Res<V> {
        match self.look(a)? {
            V::Float(f) => Ok(V::Float(f + 0.5)),
            v => Ok(v),
        }
    }

    /// `[1, 2]`
    fn bracketed(&mut self, v: &V) -> Res<V> {
        let mut parts = Vec::new();
        for item in self.drain(v)? {
            parts.push(self.text(&item)?);
        }
        self.string(format!("[{}]", parts.join(", ")))
    }

    /// `x.name(…)` where `x` may be null: what an `Optional` offers.
    pub(crate) fn optional(&mut self, c: &V, name: &str, args: &Args) -> Res<Option<V>> {
        let missing = c.is_null();
        Ok(Some(match (name, args.pos.first()) {
            ("orElse", Some(other)) => if missing { other.clone() } else { c.clone() },
            ("orElseGet", Some(f)) => if missing { self.call(f, Args::default())? } else { c.clone() },
            ("orElseThrow", None) => if missing { return self.fail(Fail::Key) } else { c.clone() },
            ("isPresent", None) => V::Bool(!missing),
            ("ifPresent", Some(f)) => {
                if !missing {
                    self.call(f, Args::of(vec![c.clone()]))?;
                }
                V::Null
            }
            _ => return Ok(None),
        }))
    }

    /// `c.name(…)` on a value that is known.
    pub(crate) fn jvm_method(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let first = args.pos.first();
        if self.r.lang == Lang::Kotlin {
            if let Some(v) = self.kotlin_method(c, name, args, site)? {
                return Ok(Some(v));
            }
        }
        match (name, first, args.pos.len()) {
            ("equals", Some(x), 1) => return Ok(Some(V::Bool(self.jvm_equal(c, x)?))),
            ("compareTo", Some(x), 1) if !matches!(c, V::Ref(_)) => return self.jvm_order(c, x).map(Some),
            _ => {}
        }
        if let V::Str(s) = c {
            return self.jvm_text(c, &s.clone(), name, args, site);
        }
        let V::Ref(id) = c else { return Ok(None) };
        match self.obj(*id).clone() {
            Obj::Tuple(parts) => {
                if let Some((order, _)) = self.as_recipe(c) {
                    return match (name, order.as_str()) {
                        ("reversed", "comparing" | "naturalOrder" | "reverseOrder" | "reversed") => {
                            self.recipe("reversed", &Args::of(vec![c.clone()])).map(Some)
                        }
                        _ => Err(Stop::Unsupported(format!("{order}.{name}"))),
                    };
                }
                match (name, parts.as_slice()) {
                    ("getKey", [key, _]) => Ok(Some(key.clone())),
                    ("getValue", [_, value]) => Ok(Some(value.clone())),
                    _ => Ok(None),
                }
            }
            Obj::List(_) | Obj::Set(_) => self.jvm_items(c, matches!(self.obj(*id), Obj::Set(_)), name, args, site),
            Obj::Map(..) => self.jvm_map(c, name, args, site),
            _ => Ok(None),
        }
    }

    fn jvm_items(&mut self, c: &V, set: bool, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        let f = match (name, given.len()) {
            ("get", 1) if !set => return self.index(c, &given[0]).map(Some),
            ("set", 2) if !set => {
                let old = self.index(c, &given[0])?;
                self.set_index(c, &given[0], given[1].clone())?;
                return Ok(Some(old));
            }
            ("add", 2) if !set => F::Insert,
            ("add" | "addLast" | "offer" | "offerLast", 1) => {
                let new = !set || {
                    let has = self.lib(F::Contains, Args::of(vec![c.clone(), given[0].clone()]), site)?;
                    !self.truthy(&has)?
                };
                self.jvm_list(c, given, if set { F::Add } else { F::Push }, site)?;
                return Ok(Some(V::Bool(new)));
            }
            ("addFirst" | "push" | "offerFirst", 1) if !set => F::PushFront,
            ("addAll", 1) => if set { F::Update } else { F::Extend },
            ("remove", 1) if !set => {
                if matches!(self.look(&given[0])?, V::Int(_)) {
                    let gone = self.index(c, &given[0])?;
                    self.jvm_list(c, given, F::RemoveAt, site)?;
                    return Ok(Some(gone));
                }
                let at = self.lib(F::IndexOf, Args::of(vec![c.clone(), given[0].clone()]), site)?;
                if !matches!(at, V::Int(i) if i >= 0) {
                    return Ok(Some(V::Bool(false)));
                }
                self.jvm_list(c, vec![at], F::RemoveAt, site)?;
                return Ok(Some(V::Bool(true)));
            }
            ("removeFirst" | "pop" | "poll" | "pollFirst", 0) if !set => F::PopFront,
            ("removeLast" | "pollLast", 0) if !set => F::Pop,
            ("getFirst" | "peek" | "peekFirst" | "findFirst" | "findAny" | "element", 0) => F::First,
            ("getLast" | "peekLast", 0) => F::Last,
            ("stream" | "parallelStream" | "iterator" | "boxed" | "sequential" | "toList" | "toArray" | "asLongStream", _) => F::Collect,
            ("mapToObj" | "mapToInt" | "mapToLong" | "mapToDouble" | "map", 1) => F::Map,
            ("anyMatch", 1) => F::Any,
            ("allMatch", 1) => F::All,
            ("noneMatch", 1) => F::NoneOf,
            ("sorted", _) => return self.in_order(c, given.first(), site),
            ("sort", 1) if !set => {
                let Some(sorted) = self.in_order(c, given.first(), site)? else { return Ok(None) };
                self.replaced(c, &sorted)?;
                return Ok(Some(V::Null));
            }
            ("max" | "min", 1) => {
                let Some(sorted) = self.in_order(c, given.first(), site)? else { return Ok(None) };
                return self.lib(if name == "max" { F::Last } else { F::First }, Args::of(vec![sorted]), site).map(Some);
            }
            ("distinct", 0) => F::Uniq,
            ("limit", 1) => F::Take,
            ("reduce", 2) => F::FoldInit,
            ("count", 0) => F::Len,
            ("indexOf", 1) => F::IndexOf,
            ("subList", 2) if !set => {
                let V::Int(end) = self.look(&given[1])? else { return Ok(None) };
                let size = self.drain(c)?.len();
                if end > size as i128 || matches!(self.look(&given[0])?, V::Int(i) if i < 0 || i > end) {
                    return self.fail(Fail::Index);
                }
                F::SliceOf
            }
            ("removeIf", 1) => {
                let kept = self.lib(F::Reject, Args::of(vec![c.clone(), given[0].clone()]), site)?;
                let (before, after) = (self.drain(c)?.len(), self.drain(&kept)?);
                let changed = before != after.len();
                if let V::Ref(id) = c {
                    *self.touch(*id) = if set { Obj::Set(after) } else { Obj::List(after) };
                }
                return Ok(Some(V::Bool(changed)));
            }
            ("containsAll", 1) => {
                for x in self.drain(&given[0])? {
                    let has = self.lib(F::Contains, Args::of(vec![c.clone(), x]), site)?;
                    if !self.truthy(&has)? {
                        return Ok(Some(V::Bool(false)));
                    }
                }
                return Ok(Some(V::Bool(true)));
            }
            ("collect", 1) => return self.collected(c, &given[0], site),
            ("toString", 0) => return self.bracketed(c).map(Some),
            _ => return Ok(None),
        };
        self.jvm_list(c, given, f, site)
    }

    /// `xs.collect(Collectors.f(…))`
    fn collected(&mut self, c: &V, how: &V, site: NodeId) -> Res<Option<V>> {
        let Some((name, parts)) = self.as_recipe(how) else { return Ok(None) };
        match (name.as_str(), parts.as_slice()) {
            ("toList" | "toUnmodifiableList", []) => self.jvm_list(c, vec![], F::Collect, site),
            ("toSet" | "toUnmodifiableSet", []) => self.jvm_list(c, vec![], F::TSet, site),
            ("counting", []) => self.jvm_list(c, vec![], F::Len, site),
            ("joining", [] | [_]) => {
                let sep = parts.first().cloned().unwrap_or(V::str(""));
                self.lib(F::Join, Args::of(vec![sep, c.clone()]), site).map(Some)
            }
            ("groupingBy", [key]) => self.jvm_list(c, vec![key.clone()], F::GroupByMap, site),
            ("toMap", [key, value, more @ ..]) if more.len() < 3 => {
                let map = self.alloc(Obj::Map(vec![], None))?;
                for x in self.drain(c)? {
                    let k = self.call(key, Args::of(vec![x.clone()]))?;
                    let has = self.lib(F::Has, Args::of(vec![map.clone(), k.clone()]), site)?;
                    let has = self.truthy(&has)?;
                    if has && more.is_empty() {
                        return self.fail(Fail::Type);
                    }
                    let mut v = self.call(value, Args::of(vec![x]))?;
                    if let (true, [both, ..]) = (has, more) {
                        let old = self.lib(F::Get, Args::of(vec![map.clone(), k.clone()]), site)?;
                        v = self.call(both, Args::of(vec![old, v]))?;
                    }
                    self.lib(F::SetKey, Args::of(vec![map.clone(), k, v]), site)?;
                }
                Ok(Some(map))
            }
            _ => Err(Stop::Unsupported(format!("Collectors.{name}"))),
        }
    }

    fn jvm_map(&mut self, c: &V, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        let of = |more: Vec<V>| Args::of([vec![c.clone()], more].concat());
        let f = match (name, given.len()) {
            ("getOrDefault", 2) => F::Get,
            ("containsKey", 1) => F::Has,
            ("containsValue", 1) => F::HasValue,
            ("keySet", 0) => F::Keys,
            ("entrySet", 0) => F::Items,
            ("putAll", 1) => F::Update,
            ("put", 2) => {
                let old = self.lib(F::Get, of(vec![given[0].clone()]), site)?;
                self.lib(F::SetKey, of(given), site)?;
                return Ok(Some(old));
            }
            ("putIfAbsent" | "computeIfAbsent" | "computeIfPresent" | "merge" | "compute", 2 | 3) => {
                let key = given[0].clone();
                let old = self.lib(F::Get, of(vec![key.clone()]), site)?;
                let missing = self.lib(F::IsNull, Args::of(vec![old.clone()]), site)?;
                let missing = self.truthy(&missing)?;
                let new = match (name, missing) {
                    ("putIfAbsent", true) => given[1].clone(),
                    ("computeIfAbsent", true) => self.call(&given[1], Args::of(vec![key.clone()]))?,
                    ("merge", true) if given.len() == 3 => given[1].clone(),
                    ("merge", false) if given.len() == 3 => self.call(&given[2], Args::of(vec![old.clone(), given[1].clone()]))?,
                    ("computeIfPresent", false) | ("compute", _) => self.call(&given[1], Args::of(vec![key.clone(), old.clone()]))?,
                    _ => return Ok(Some(old)),
                };
                if self.look(&new)?.is_null() {
                    self.lib(F::Delete, of(vec![key]), site)?;
                } else {
                    self.lib(F::SetKey, of(vec![key, new.clone()]), site)?;
                }
                return Ok(Some(if name == "putIfAbsent" { V::Null } else { new }));
            }
            ("forEach", 1) => {
                let pairs = self.lib(F::Items, of(vec![]), site)?;
                for pair in self.drain(&pairs)? {
                    let pair = self.drain(&pair)?;
                    self.call(&given[0], Args::of(pair))?;
                }
                return Ok(Some(V::Null));
            }
            _ => return Ok(None),
        };
        self.jvm_list(c, given, f, site)
    }

    fn jvm_text(&mut self, c: &V, s: &str, name: &str, args: &Args, site: NodeId) -> Res<Option<V>> {
        let given = args.pos.clone();
        let size = self.letters(s).len() as i128;
        let f = match (name, given.len()) {
            ("charAt", 1) => return self.index(c, &given[0]).map(Some),
            ("substring" | "subSequence", 1 | 2) => {
                let V::Int(from) = self.look(&given[0])? else { return Ok(None) };
                let to = match given.get(1) {
                    Some(to) => match self.look(to)? {
                        V::Int(to) => to,
                        _ => return Ok(None),
                    },
                    None => size,
                };
                if from < 0 || to > size || from > to {
                    return self.fail(Fail::Index);
                }
                F::Substring
            }
            ("equalsIgnoreCase", 1) => {
                let mine = self.lib(F::Lower, Args::of(vec![c.clone()]), site)?;
                if self.look(&given[0])?.is_null() {
                    return Ok(Some(V::Bool(false)));
                }
                let other = self.lib(F::Lower, Args::of(vec![given[0].clone()]), site)?;
                return Ok(Some(V::Bool(self.eq(&mine, &other)?)));
            }
            ("isBlank", 0) => return Ok(Some(V::Bool(s.trim().is_empty()))),
            ("toCharArray" | "chars", 0) => F::Chars,
            ("concat", 1) => return self.binary(Op::Add, c, &given[0]).map(Some),
            ("intern" | "toString", 0) => return Ok(Some(c.clone())),
            ("formatted", _) => F::Printf,
            ("split", 1 | 2) | ("replaceAll" | "replaceFirst", 2) | ("matches", 1) => {
                let pattern = self.text_of(&given[0])?;
                let simple = pattern.as_ref().is_some_and(|p| plain(p) && !p.is_empty()) && name != "matches";
                let written = |v: &V| matches!(v, V::Str(t) if t.contains(['$', '\\']));
                if !simple || name == "split" && given.len() > 1 || given.get(1).is_some_and(written) {
                    let callee = self.global(&format!("String.{name}"));
                    return self.ask(callee, Args::of([vec![c.clone()], given].concat()), false, site).map(Some);
                }
                if name != "split" {
                    if name == "replaceAll" { F::Replace } else { F::ReplaceFirst }
                } else {
                    // The empty texts at the end are not given.
                    let mut parts: Vec<&str> = s.split(&**pattern.as_ref().expect("simple")).collect();
                    while parts.len() > 1 && parts.last().is_some_and(|p| p.is_empty()) {
                        parts.pop();
                    }
                    if parts == [""] && !s.is_empty() {
                        parts.clear();
                    }
                    let parts = parts.into_iter().map(V::str).collect();
                    return self.list(parts).map(Some);
                }
            }
            _ => return Ok(None),
        };
        self.jvm_list(c, given, f, site)
    }

    /// `==` on two texts compares addresses, and a letter is a number: said
    /// where it is sure, refused where it is not.
    pub(crate) fn jvm_operator(&mut self, op: Op, a: (&V, Op), b: (&V, Op)) -> Res<Option<V>> {
        if !matches!(op, Op::Eq | Op::Ne | Op::Add | Op::Sub) {
            return Ok(None);
        }
        let (x, y) = (self.look(a.0)?, self.look(b.0)?);
        let letter = |v: &V| match v {
            V::Str(s) if s.chars().count() == 1 => s.chars().next(),
            _ => None,
        };
        let written = |op: Op| a.1 == op || b.1 == op;
        if self.r.lang == Lang::Kotlin && matches!(op, Op::Add | Op::Sub) {
            if let Some(v) = self.kotlin_operator(op, &x, &y)? {
                return Ok(Some(v));
            }
        }
        match (op, &x, &y) {
            (Op::Sub, V::Str(_), V::Str(_)) => Ok(letter(&x).zip(letter(&y)).map(|(a, b)| V::Int(a as i128 - b as i128))),
            (Op::Add, V::Str(_), V::Int(_)) | (Op::Add, V::Int(_), V::Str(_)) if written(Op::Char) => {
                Err(Stop::Unsupported("a letter as a number".into()))
            }
            (Op::Eq | Op::Ne, V::Str(_), V::Str(_)) if self.r.lang == Lang::Java && !written(Op::Char) => {
                if !written(Op::Str) && letter(&x).is_some() && letter(&y).is_some() {
                    return Ok(None);
                }
                Err(Stop::Unsupported("== on texts".into()))
            }
            _ => Ok(None),
        }
    }
}
