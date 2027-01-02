//! What a written type says about the values to invent.
use crate::world::{kind, Hint, Names, PathId, World, P};
use sci_uast::Lang;

#[derive(Clone, Debug, Default)]
pub struct Ty {
    pub hint: Hint,
    /// Element type of a sequence, value type of a map.
    pub each: Option<Box<Ty>>,
    key: Option<Box<Ty>>,
    fields: Vec<Ty>,
}

fn of(kinds: u16) -> Ty {
    Ty { hint: Hint { kinds, declared: true, ..Hint::default() }, ..Ty::default() }
}

fn merge(a: Ty, b: Ty) -> Ty {
    let some = |x: Option<Box<Ty>>, y: Option<Box<Ty>>| match (x, y) {
        (Some(x), Some(y)) => Some(Box::new(merge(*x, *y))),
        (x, y) => x.or(y),
    };
    Ty {
        hint: Hint {
            kinds: a.hint.kinds | b.hint.kinds,
            arity: a.hint.arity.max(b.hint.arity),
            null: a.hint.null || b.hint.null,
            unsigned: a.hint.unsigned && b.hint.unsigned,
            declared: a.hint.declared || b.hint.declared,
            ..Hint::default()
        },
        each: some(a.each, b.each),
        key: some(a.key, b.key),
        fields: if a.fields.is_empty() { b.fields } else { a.fields },
    }
}

/// Split at `sep` outside brackets.
fn split(s: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0i32, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '[' | '(' | '<' | '{' => depth += 1,
            ']' | ')' | '}' => depth -= 1,
            '>' if !s[..i].ends_with(['=', '-']) => depth -= 1,
            _ if c == sep && depth == 0 => {
                out.push(&s[from..i]);
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

pub fn parse(text: &str, lang: Lang, depth: usize) -> Ty {
    let mut s = text.trim().trim_matches(['"', '\'']);
    if depth > 8 || s.is_empty() {
        return Ty::default();
    }
    let parts = split(s, '|');
    if parts.len() > 1 {
        return parts.into_iter().map(|p| parse(p, lang, depth + 1)).reduce(merge).unwrap_or_default();
    }
    if lang == Lang::Go {
        if let Some(rest) = s.strip_prefix("map[") {
            if let Some((k, v)) = rest.split_once(']') {
                return map(parse(k, lang, depth + 1), parse(v, lang, depth + 1));
            }
        }
        if let Some(rest) = s.strip_prefix("[]").or_else(|| s.strip_prefix("...")) {
            return list(parse(rest, lang, depth + 1));
        }
    }
    if lang == Lang::Swift {
        if s.contains("->") {
            return Ty::default();
        }
        if let Some(inner) = s.strip_suffix('!') {
            return parse(inner, lang, depth + 1);
        }
        for word in ["some ", "any ", "inout ", "@escaping "] {
            if let Some(rest) = s.strip_prefix(word) {
                return parse(rest, lang, depth + 1);
            }
        }
        // `[String: Int]`
        if let Some(inside) = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let [key, value] = split(inside, ':')[..] {
                return map(parse(key, lang, depth + 1), parse(value, lang, depth + 1));
            }
        }
        if matches!(s, "Character" | "Substring") {
            return of(kind::STR);
        }
        if s == "CGFloat" {
            return of(kind::FLOAT | kind::INT);
        }
        if matches!(s.split('<').next(), Some("ArraySlice" | "ContiguousArray")) {
            return parse(&s.replacen("ArraySlice", "Array", 1).replacen("ContiguousArray", "Array", 1), lang, depth + 1);
        }
    }
    if matches!(lang, Lang::C | Lang::Cpp) {
        // `const char*`, `unsigned int`: the spaces that part two words.
        if s.contains(' ') {
            return parse(&s.replace(' ', ""), lang, depth + 1);
        }
        let bare = s.trim_start_matches("const");
        if matches!(bare, "char*" | "char[]" | "char*const") {
            return of(kind::STR);
        }
        if let Some(inner) = bare.strip_suffix('*') {
            // A pointer to numbers is an array; to a struct, the struct.
            let inner = parse(inner, lang, depth + 1);
            return if inner.hint.kinds & kind::NUM != 0 { list(inner) } else { inner };
        }
    }
    // `? extends T`
    if let Some(rest) = s.strip_prefix('?').filter(|_| crate::jvm::is(lang)) {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("extends ").or_else(|| rest.strip_prefix("super ")).unwrap_or("");
        return parse(rest, lang, depth + 1);
    }
    loop {
        let before = s;
        for prefix in ["&", "*", "const", "mut", "dyn", "impl", "readonly", "'a", "?"] {
            // `const` glued to the type: types are spelled without spaces.
            if let Some(rest) = s.strip_prefix(prefix) {
                if prefix.len() == 1 || rest.starts_with(|c: char| c.is_uppercase() || c == '&')
                    || matches!(rest, "str" | "int" | "string" | "char" | "bool" | "double" | "float")
                    || rest.starts_with("std::") || rest.starts_with('[')
                {
                    s = rest;
                    if prefix == "?" {
                        let mut inner = parse(s, lang, depth + 1);
                        inner.hint.null = true;
                        return inner;
                    }
                }
            }
        }
        s = s.trim_end_matches(['&', '*']);
        if s == before {
            break;
        }
    }
    if let Some(inner) = s.strip_suffix('?') {
        let mut inner = parse(inner, lang, depth + 1);
        inner.hint.null = true;
        return inner;
    }
    if let Some(inner) = s.strip_suffix("[]") {
        return list(parse(inner, lang, depth + 1));
    }
    let open = s.find(['<', '[', '(', '{']);
    let (head, args) = match open {
        Some(i) if s.ends_with(['>', ']', ')', '}']) && s.len() > i + 1 => {
            (&s[..i], split(&s[i + 1..s.len() - 1], ','))
        }
        _ => (s, Vec::new()),
    };
    let arg = |i: usize| args.get(i).map_or_else(Ty::default, |a| parse(a, lang, depth + 1));
    let name = head.rsplit(['.', ':', '\\']).next().unwrap_or(head);
    if name.is_empty() {
        return match s.as_bytes().first() {
            // Rust slice `[T]`, `[T;3]`; TypeScript tuple `[A,B]`.
            Some(b'[') if args.len() == 1 => {
                list(parse(args[0].split(';').next().unwrap_or(""), lang, depth + 1))
            }
            Some(b'(') if args.len() == 1 => arg(0),
            Some(b'[' | b'(') if s != "()" => tuple((0..args.len()).map(arg).collect()),
            Some(b'{') => of(kind::OBJ),
            _ => Ty::default(),
        };
    }
    let lower = name.to_ascii_lowercase();
    // `Counter` is a map in Python and somebody's struct elsewhere.
    let foreign = match lower.as_str() {
        _ if matches!(lang, Lang::Go | Lang::Php) => name.len() > 2 && name.starts_with(|c: char| c.is_uppercase()),
        "counter" | "text" | "deque" | "defaultdict" | "ordereddict" | "anystr" | "supportsindex" => lang != Lang::Python,
        "record" => lang != Lang::TypeScript,
        "task" => lang != Lang::CSharp,
        "pair" => lang != Lang::Cpp,
        "box" | "rc" | "arc" | "cow" => lang != Lang::Rust,
        "hash" => lang != Lang::Ruby,
        _ => false,
    };
    if foreign {
        return of(kind::OBJ);
    }
    match lower.as_str() {
        "int" | "integer" | "long" | "longlong" | "short" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" | "int8" | "int16" | "int32" | "int64" | "int32_t" | "int64_t" | "int16_t"
        | "int8_t" | "ssize_t" | "ptrdiff_t" | "bigint" | "rune" | "supportsindex" => of(kind::INT),
        "usize" | "u8" | "u16" | "u32" | "u64" | "u128" | "uint" | "uint8" | "uint16" | "uint32"
        | "uint64" | "size_t" | "uint8_t" | "uint32_t" | "uint64_t" | "uint16_t" | "unsigned"
        | "unsignedint" | "byte" | "ulong" | "ushort" | "unsignedlong" => {
            let mut ty = of(kind::INT);
            ty.hint.unsigned = true;
            ty
        }
        "number" => of(kind::INT | kind::FLOAT),
        "float" | "double" | "f32" | "f64" | "decimal" | "float32" | "float64" => of(kind::FLOAT | kind::INT),
        "bool" | "boolean" => of(kind::BOOL),
        "str" | "string" | "anystr" | "string_view" | "text" if args.is_empty() => of(kind::STR),
        "character" | "charsequence" if crate::jvm::is(lang) => of(kind::STR),
        "arraylist" | "linkedlist" | "stream" | "arraydeque" | "queue" if crate::jvm::is(lang) => list(arg(0)),
        "intstream" | "intarray" | "longarray" if crate::jvm::is(lang) => list(of(kind::INT)),
        "linkedhashset" | "treeset" if crate::jvm::is(lang) => Ty { each: Some(Box::new(arg(0))), ..of(kind::SET) },
        "linkedhashmap" | "treemap" | "concurrenthashmap" | "concurrentmap" if crate::jvm::is(lang) => map(arg(0), arg(1)),
        "char" => of(if matches!(lang, Lang::C | Lang::Cpp) { kind::INT } else { kind::STR }),
        "bytes" | "bytearray" => of(kind::BYTES),
        "none" | "null" | "undefined" | "nil" | "nonetype" => {
            Ty { hint: Hint { null: true, ..Hint::default() }, ..Ty::default() }
        }
        "list" | "sequence" | "iterable" | "iterator" | "collection" | "vec" | "vector" | "array"
        | "ienumerable" | "ilist" | "icollection" | "ireadonlylist" | "mutablesequence" | "deque"
        | "vecdeque" | "readonlyarray" | "span" | "ireadonlycollection" | "generator" | "container" => {
            list(arg(0))
        }
        "set" | "hashset" | "frozenset" | "abstractset" | "mutableset" | "btreeset" | "iset"
        | "readonlyset" | "unordered_set" => {
            let mut ty = of(kind::SET);
            ty.each = Some(Box::new(arg(0)));
            ty
        }
        "dict" | "mapping" | "mutablemapping" | "map" | "hashmap" | "btreemap" | "record"
        | "dictionary" | "idictionary" | "unordered_map" | "hash" | "defaultdict" | "counter"
        | "ordereddict" => map(arg(0), arg(1)),
        "tuple" if args.len() == 2 && args[1] == "..." => list(arg(0)),
        "tuple" if !args.is_empty() => tuple((0..args.len()).map(arg).collect()),
        "tuple" => of(kind::LIST),
        "pair" => tuple(vec![arg(0), arg(1)]),
        "optional" | "option" => {
            let mut inner = arg(0);
            inner.hint.null = true;
            inner
        }
        "union" => (0..args.len()).map(arg).reduce(merge).unwrap_or_default(),
        "literal" => {
            let quoted = args.iter().any(|a| a.starts_with(['"', '\'']));
            of(if quoted { kind::STR } else { kind::INT })
        }
        "box" | "rc" | "arc" | "final" | "classvar" | "annotated" | "promise" | "task" | "cow"
        | "readonly" | "shared_ptr" | "unique_ptr" | "awaitable" => arg(if lower == "cow" { args.len().max(1) - 1 } else { 0 }),
        "any" | "object" | "unknown" | "mixed" | "auto" | "var" | "interface" | "self" | "type"
        | "void" | "_" => Ty::default(),
        // `T`, `K`: a type parameter says nothing.
        _ if name.len() <= 2 && name.chars().all(|c| c.is_uppercase() || c.is_numeric()) => Ty::default(),
        // Aliases such as `ExpOrStr`: do not commit.
        _ if name.contains("Or") => Ty::default(),
        _ => of(kind::OBJ),
    }
}

fn list(each: Ty) -> Ty {
    Ty { each: Some(Box::new(each)), ..of(kind::LIST) }
}

fn map(key: Ty, each: Ty) -> Ty {
    Ty { each: Some(Box::new(each)), key: Some(Box::new(key)), ..of(kind::MAP) }
}

fn tuple(fields: Vec<Ty>) -> Ty {
    let mut ty = of(kind::TUPLE);
    ty.hint.arity = fields.len().min(16) as u8;
    ty.fields = fields;
    ty
}

/// Both functions declare the parameter: keep what they agree on.
pub fn meet(a: Ty, b: Ty) -> Ty {
    if a.hint.kinds == 0 {
        return Ty { hint: Hint { null: a.hint.null || b.hint.null, ..b.hint }, ..b };
    }
    if b.hint.kinds == 0 {
        return Ty { hint: Hint { null: a.hint.null || b.hint.null, ..a.hint }, ..a };
    }
    let both = a.hint.kinds & b.hint.kinds;
    let some = |x: &Option<Box<Ty>>, y: &Option<Box<Ty>>| match (x, y) {
        (Some(x), Some(y)) => Some(Box::new(meet((**x).clone(), (**y).clone()))),
        (x, y) => x.clone().or(y.clone()),
    };
    let (each, key) = (some(&a.each, &b.each), some(&a.key, &b.key));
    let fields = if a.fields.len() == b.fields.len() {
        a.fields.iter().zip(&b.fields).map(|(x, y)| meet(x.clone(), y.clone())).collect()
    } else if a.fields.is_empty() {
        b.fields.clone()
    } else {
        a.fields.clone()
    };
    let first = a.hint.kinds;
    let mut out = merge(a, b);
    // Disjoint kinds: keep the first one's, so a value stays of a declared type.
    out.hint.kinds = if both != 0 { both } else { first };
    Ty { each, key, fields, ..out }
}

/// Teach the world what `ty` says of `path`.
pub fn apply(world: &mut World, names: &Names, path: PathId, ty: &Ty, depth: usize) {
    if depth > 6 {
        return;
    }
    world.learn(path, |h| {
        *h = Hint { variadic: h.variadic, truth: h.truth, ..ty.hint };
    });
    if let Some(each) = &ty.each {
        let elem = world.path(P::Elem(path, 0), names);
        apply(world, names, elem, each, depth + 1);
    }
    if let Some(key) = &ty.key {
        let elem = world.path(P::Key(path, 0), names);
        apply(world, names, elem, key, depth + 1);
    }
    for (i, field) in ty.fields.iter().enumerate() {
        let elem = world.path(P::Field(path, i as u32), names);
        apply(world, names, elem, field, depth + 1);
    }
}
