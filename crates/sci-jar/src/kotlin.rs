//! What the Kotlin compiler wrote of a source file, written back as Kotlin: a
//! class file alone does not tell an extension from a function that takes one
//! more argument, nor which arguments may be left out.
use crate::class::{Class, Meta};
use crate::proto::{Message, Value};
use crate::Out;

const NAMES: [&str; 40] = [
    "Any", "Nothing", "Unit", "Throwable", "Number", "Byte", "Double", "Float", "Int", "Long", "Short", "Boolean", "Char", "CharSequence", "String",
    "Comparable", "Enum", "Array", "ByteArray", "DoubleArray", "FloatArray", "IntArray", "LongArray", "ShortArray", "BooleanArray", "CharArray",
    "Cloneable", "Annotation", "collections/Iterable", "collections/MutableIterable", "collections/Collection", "collections/MutableCollection",
    "collections/List", "collections/MutableList", "collections/Set", "collections/MutableSet", "collections/Map", "collections/MutableMap",
    "collections/Map.Entry", "collections/MutableMap.MutableEntry",
];
const LATER: [&str; 4] = ["collections/Iterator", "collections/MutableIterator", "collections/ListIterator", "collections/MutableListIterator"];

const WORDS: [&str; 29] = [
    "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if", "in", "interface", "is", "null", "object", "package", "return",
    "super", "this", "throw", "true", "try", "typealias", "typeof", "val", "var", "when", "while", "yield",
];

/// The bytes that a list of texts holds, one a letter; older compilers put
/// seven bits in each.
fn bytes(d1: &[String]) -> Option<Vec<u8>> {
    let letters = || d1.iter().flat_map(|s| s.chars());
    let first = letters().next()?;
    if first == '\0' {
        return Some(letters().skip(1).map(|c| c as u32 as u8).collect());
    }
    let skip = usize::from(first == '\u{ffff}');
    let seven: Vec<u16> = letters().skip(skip).map(|c| ((c as u32 + 0x7f) & 0x7f) as u16).collect();
    let mut out = Vec::with_capacity(seven.len());
    for i in 0..7 * seven.len() / 8 {
        let (at, bit) = (i + i / 7, i % 7);
        out.push((seven.get(at)? >> bit | (seven.get(at + 1)? & ((1 << (bit + 1)) - 1)) << (7 - bit)) as u8);
    }
    Some(out)
}

fn names(table: Message, d2: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for r in table.all(1) {
        for _ in 0..r.number(1).unwrap_or(1).min(1 << 16) {
            let at = out.len();
            let known = |n: u64| NAMES.iter().chain(&LATER).nth(n as usize).map(|n| format!("kotlin/{n}"));
            let mut s = match (r.one(6), r.number(2).and_then(known)) {
                (Some(s), _) => s.text(),
                (_, Some(s)) => s,
                _ => d2.get(at).cloned().unwrap_or_default(),
            };
            if let [from, to] = r.numbers(4)[..] {
                s = s.chars().skip(from as usize).take(to.saturating_sub(from) as usize).collect();
            }
            if let [from, to] = r.numbers(5)[..] {
                if let (Some(from), Some(to)) = (char::from_u32(from as u32), char::from_u32(to as u32)) {
                    s = s.replace(from, &to.to_string());
                }
            }
            let kind = r.number(3).unwrap_or(0);
            if kind == 2 && s.len() >= 2 && s.is_char_boundary(1) {
                s = s[1..s.len() - 1].to_owned();
            }
            if kind != 0 {
                s = s.replace('$', ".");
            }
            out.push(s);
        }
    }
    out
}

struct Writer<'a, 'o> {
    names: Vec<String>,
    /// Types that several places share.
    table: Vec<Message<'a>>,
    /// Type parameters in sight, by number.
    vars: Vec<(u64, String)>,
    out: &'o mut Out,
}

fn quoted(name: &str) -> String {
    let plain = !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c == '_' || c.is_alphanumeric()) && !WORDS.contains(&name);
    if plain { name.to_owned() } else { format!("`{name}`") }
}

/// `protected`, or nothing for what everyone sees; `None` for the rest.
fn seen(flags: u64) -> Option<&'static str> {
    match flags >> 1 & 7 {
        3 => Some(""),
        2 => Some("protected "),
        _ => None,
    }
}

const MODES: [&str; 4] = ["", "open ", "abstract ", "sealed "];

fn mode(flags: u64) -> &'static str {
    MODES[(flags >> 4 & 3) as usize]
}

impl<'a> Writer<'a, '_> {
    fn name(&self, i: Option<u64>) -> String {
        i.and_then(|i| self.names.get(i as usize)).map_or("_", |n| n).to_owned()
    }

    /// The type of `m` at `field`, or by its number at `id`.
    fn at(&self, m: Message<'a>, field: u32, id: u32) -> Option<Message<'a>> {
        m.one(field).or_else(|| self.table.get(m.number(id)? as usize).copied())
    }

    fn many(&self, m: Message<'a>, field: u32, id: u32) -> Vec<Message<'a>> {
        m.all(field).chain(m.numbers(id).into_iter().filter_map(|i| self.table.get(i as usize).copied())).collect()
    }

    fn ty(&mut self, t: Option<Message<'a>>, depth: u32) -> String {
        let Some(t) = t.filter(|_| depth < 24) else { return "kotlin.Any?".into() };
        let null = if t.number(3) == Some(1) { "?" } else { "" };
        if let Some(var) = t.number(7) {
            let name = self.vars.iter().rev().find(|v| v.0 == var).map_or("kotlin.Any", |v| &v.1);
            return format!("{name}{null}");
        }
        if t.number(9).is_some() {
            return self.name(t.number(9)) + null;
        }
        let class = self.name(t.number(6));
        let given: Vec<Message> = t.all(2).collect();
        let extends = t.all(100).any(|a| self.name(a.number(1)) == "kotlin/ExtensionFunctionType");
        if let Some(n) = class.strip_prefix("kotlin/Function").and_then(|n| n.parse::<usize>().ok()).filter(|n| given.len() == n + 1) {
            let mut parts: Vec<String> = given.iter().map(|a| self.ty(self.at(*a, 2, 3), depth + 1)).collect();
            let mut ret = parts.pop().unwrap_or_default();
            // A function that waits gets one more parameter: what goes on after it.
            let waits = t.number(1).unwrap_or(0) & 1 == 1 && n > 0;
            if waits {
                let after = given.get(n - 1).and_then(|a| self.at(*a, 2, 3)).and_then(|c| c.all(2).next());
                ret = self.ty(after.and_then(|a| self.at(a, 2, 3)), depth + 1);
                parts.pop();
            }
            let on = if extends && !parts.is_empty() { format!("{}.", parts.remove(0)) } else { String::new() };
            let said = format!("{}{on}({}) -> {ret}", if waits { "suspend " } else { "" }, parts.join(", "));
            return if null.is_empty() && depth == 0 { said } else { format!("({said}){null}") };
        }
        // A class inside a function has no name that others can say.
        if class.starts_with('.') || class == "_" {
            return "kotlin.Any".to_owned() + null;
        }
        self.out.names.insert(class.replace('.', "$"));
        let mut said = class.split(['/', '.']).map(quoted).collect::<Vec<_>>().join(".");
        if !given.is_empty() {
            let all: Vec<String> = given
                .iter()
                .map(|a| match a.number(1).unwrap_or(2) {
                    3 => "*".to_owned(),
                    0 => format!("in {}", self.ty(self.at(*a, 2, 3), depth + 1)),
                    1 => format!("out {}", self.ty(self.at(*a, 2, 3), depth + 1)),
                    _ => self.ty(self.at(*a, 2, 3), depth + 1),
                })
                .collect();
            said = format!("{said}<{}>", all.join(", "));
        }
        said + null
    }

    /// `<T : A>`, and what is left of the bounds: ` where T : B`.
    fn vars(&mut self, m: Message<'a>, field: u32) -> (String, String) {
        let list: Vec<Message> = m.all(field).collect();
        for v in &list {
            let name = quoted(&self.name(v.number(2)));
            self.vars.push((v.number(1).unwrap_or(0), name));
        }
        let (mut out, mut rest) = (Vec::new(), Vec::new());
        for v in &list {
            let name = quoted(&self.name(v.number(2)));
            let way = ["in ", "out ", ""][v.number(4).unwrap_or(2).min(2) as usize];
            let mut said = format!("{way}{name}");
            for (i, bound) in self.many(*v, 5, 6).into_iter().enumerate() {
                let bound = self.ty(Some(bound), 1);
                if i == 0 { said += &format!(" : {bound}") } else { rest.push(format!("{name} : {bound}")) }
            }
            out.push(said);
        }
        let rest = if rest.is_empty() { String::new() } else { format!(" where {}", rest.join(", ")) };
        (if out.is_empty() { String::new() } else { format!("<{}>", out.join(", ")) }, rest)
    }

    /// `(a: A, vararg b: B, c: C = 0)`; `word` goes before some of them.
    fn params(&mut self, m: Message<'a>, field: u32, word: &dyn Fn(&str) -> &'static str) -> String {
        let list: Vec<Message> = m.all(field).collect();
        let each = list.into_iter().map(|p| {
            let name = self.name(p.number(2));
            let many = self.at(p, 4, 6);
            let ty = match many {
                Some(of) => self.ty(Some(of), 0),
                None => self.ty(self.at(p, 3, 5), 0),
            };
            let default = if p.number(1).unwrap_or(0) & 2 != 0 { " = 0" } else { "" };
            format!("{}{}{}: {ty}{default}", if many.is_some() { "vararg " } else { "" }, word(&name), quoted(&name))
        });
        format!("({})", each.collect::<Vec<_>>().join(", "))
    }

    fn function(&mut self, m: Message<'a>, interface: bool) {
        let flags = m.number(9).unwrap_or(6);
        // Those that a class only inherits are said by the one it has them from.
        let (Some(seen), true) = (seen(flags), flags >> 6 & 3 != 1) else { return };
        let depth = self.vars.len();
        let (vars, rest) = self.vars(m, 4);
        let on = self.receiver(m, 5, 8);
        let params = self.params(m, 6, &|_| "");
        let ret = self.ty(self.at(m, 3, 7), 0);
        let words: String = [(8, "operator "), (9, "infix "), (13, "suspend ")].iter().filter(|(bit, _)| flags >> bit & 1 == 1).map(|w| w.1).collect();
        let mode = if interface && flags >> 4 & 3 == 2 { "" } else { mode(flags) };
        // An interface has functions with a body too: they are not asked of a lambda.
        let body = if interface && flags >> 4 & 3 != 2 { " { throw 0 }" } else { "" };
        let vars = if vars.is_empty() { vars } else { vars + " " };
        let name = quoted(&self.name(m.number(2)));
        self.out.line(&format!("{seen}{mode}{words}fun {vars}{on}{name}{params}: {ret}{rest}{body}"));
        self.vars.truncate(depth);
    }

    fn receiver(&mut self, m: Message<'a>, field: u32, id: u32) -> String {
        match self.at(m, field, id) {
            // Not 0: the type of a function is then in parentheses.
            Some(t) => self.ty(Some(t), 1) + ".",
            None => String::new(),
        }
    }

    fn property(&mut self, m: Message<'a>, but: &[String]) {
        let flags = m.number(11).unwrap_or(518);
        let name = self.name(m.number(2));
        let (Some(seen), false) = (seen(flags), but.contains(&name) || flags >> 6 & 3 == 1) else { return };
        let depth = self.vars.len();
        let (vars, rest) = self.vars(m, 4);
        let on = self.receiver(m, 5, 10);
        let ty = self.ty(self.at(m, 3, 9), 0);
        let vars = if vars.is_empty() { vars } else { vars + " " };
        let get = if on.is_empty() { "" } else { " get() = 0" };
        self.out.line(&format!("{seen}{}{} {vars}{on}{}: {ty}{rest}{get}", mode(flags), if flags >> 8 & 1 == 1 { "var" } else { "val" }, quoted(&name)));
        self.vars.truncate(depth);
    }

    fn alias(&mut self, m: Message<'a>) {
        if seen(m.number(1).unwrap_or(6)).is_none() {
            return;
        }
        let depth = self.vars.len();
        let (vars, _) = self.vars(m, 3);
        let ty = self.ty(self.at(m, 6, 7).or_else(|| self.at(m, 4, 5)), 0);
        self.out.line(&format!("typealias {}{vars} = {ty}", quoted(&self.name(m.number(2)))));
        self.vars.truncate(depth);
    }
}

fn open<'a, 'o>(bytes: &'a [u8], d2: &[String], out: &'o mut Out) -> Option<(Writer<'a, 'o>, Message<'a>)> {
    let (table, rest) = Message::first(bytes)?;
    Some((Writer { names: names(table, d2), table: rest.one(30).map(|t| t.all(1).collect()).unwrap_or_default(), vars: Vec::new(), out }, rest))
}

/// The class `c`, with inside it what `nested` writes; `around` holds the type
/// parameters of the classes around an inner one.
pub fn class(c: &Class, meta: &Meta, around: &[(u64, String)], out: &mut Out, nested: &mut dyn FnMut(&mut Out, &[(u64, String)])) -> Option<()> {
    let bytes = bytes(&meta.d1)?;
    let (mut w, m) = open(&bytes, &meta.d2, out)?;
    w.vars.extend_from_slice(around);
    let flags = m.number(1).unwrap_or(6);
    let kind = flags >> 6 & 7;
    let seen = seen(flags)?;
    let full = w.name(m.number(3));
    let name = quoted(full.rsplit(['/', '.']).next()?);
    let (vars, rest) = w.vars(m, 5);
    let is = |bit: u32| flags >> bit & 1 == 1;
    let interface = kind == 1;
    let mut head = seen.to_owned();
    if !interface && kind < 5 {
        head += mode(flags);
    }
    for (bit, word) in [(9, "inner "), (10, "data "), (13, "value "), (14, "fun ")] {
        if is(bit) {
            head += word;
        }
    }
    head += ["class", "interface", "enum class", "class", "annotation class", "object", "companion object", "class"][kind as usize];
    head = format!("{head} {name}{vars}");
    let makers: Vec<Message> = m.all(8).collect();
    let mut said = Vec::new();
    if let (Some(first), true) = (makers.iter().find(|m| m.number(1).unwrap_or(6) >> 4 & 1 == 0), kind < 5 && kind != 2) {
        let props: Vec<String> = m.all(10).filter(|p| p.number(5).is_none() && p.one(5).is_none()).map(|p| w.name(p.number(2))).collect();
        // The components of a data class, in order.
        let own = |n: &str| if is(10) && props.iter().any(|p| p == n) { "val " } else { "" };
        if is(10) {
            said = first.all(2).map(|p| w.name(p.number(2))).collect();
        }
        let params = w.params(*first, 2, &own);
        let hidden = self::seen(first.number(1).unwrap_or(6)).is_none();
        head += &if hidden { format!(" private constructor{params}") } else { params };
    }
    let above: Vec<String> = w.many(m, 6, 2).into_iter().map(|t| w.ty(Some(t), 1)).filter(|t| t != "kotlin.Any").collect();
    if !above.is_empty() {
        head += &format!(" : {}", above.join(", "));
    }
    w.out.above.extend([&c.above].into_iter().chain(&c.interfaces).filter(|n| !n.is_empty()).cloned());
    w.out.line(&format!("{head}{rest} {{"));
    if kind == 2 {
        let all: Vec<String> = m.all(13).map(|e| quoted(&w.name(e.number(1)))).collect();
        w.out.line(&format!("{};", all.join(", ")));
    }
    for second in makers.iter().filter(|m| m.number(1).unwrap_or(6) >> 4 & 1 == 1) {
        if let Some(seen) = self::seen(second.number(1).unwrap_or(6)) {
            let params = w.params(*second, 2, &|_| "");
            w.out.line(&format!("{seen}constructor{params}"));
        }
    }
    m.all(10).for_each(|p| w.property(p, &said));
    m.all(9).for_each(|f| w.function(f, interface));
    let inside = w.vars;
    nested(w.out, &inside);
    w.out.line("}");
    Some(())
}

/// The functions and the properties of a file outside any class.
pub fn file(meta: &Meta, out: &mut Out) -> Option<()> {
    let bytes = bytes(&meta.d1)?;
    let (mut w, m) = open(&bytes, &meta.d2, out)?;
    m.all(5).for_each(|a| w.alias(a));
    m.all(4).for_each(|p| w.property(p, &[]));
    m.all(3).for_each(|f| w.function(f, false));
    Some(())
}

/// The packages of `META-INF/x.kotlin_module`, with the classes that hold
/// their functions.
pub fn module(bytes: &[u8]) -> Vec<(String, Vec<String>)> {
    let int = |i: usize| bytes.get(4 * i..4 * i + 4).map(|b| u32::from_be_bytes(b.try_into().expect("four")) as usize);
    let Some(count) = int(0).filter(|n| *n < 16) else { return Vec::new() };
    // After its version, the later ones have flags.
    let version = int(1).zip(int(2)).unwrap_or_default();
    let skip = 4 * (1 + count + usize::from(version >= (1, 4)));
    let rest = Message(bytes.get(skip..).unwrap_or_default());
    rest.filter_map(|(f, v)| match v {
        Value::Bytes(b) if f == 1 => Some(Message(b)),
        _ => None,
    })
    .map(|p| {
        let package = p.one(1).map(Message::text).unwrap_or_default().replace('.', "/");
        // A file may be a part of a class made of several: that one is named.
        let (whole, of): (Vec<Message>, _) = (p.all(4).collect(), p.numbers(3));
        let class = |(i, n): (usize, Message)| {
            let n = of.get(i).and_then(|w| whole.get((*w as usize).checked_sub(1)?)).map_or_else(|| n.text(), |w| w.text());
            if package.is_empty() { n } else { format!("{package}/{n}") }
        };
        (package.clone(), p.all(2).enumerate().map(class).collect())
    })
    .collect()
}
