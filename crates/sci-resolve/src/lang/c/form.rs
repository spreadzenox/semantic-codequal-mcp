//! What one C or C++ file says, before any other file is known.
use crate::unit::Name;
use sci_uast::Op;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A type as written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Type {
    /// Not written, or not understood.
    No,
    /// `auto`: the type of the value.
    Auto,
    Named(Arc<Path>),
    /// A class without a name, by its number in this file.
    Local(u32),
    Const(Arc<Type>),
    /// `&`; `true` for `&&`.
    Ref(Arc<Type>, bool),
    /// `*` and `[]`
    Ptr(Arc<Type>),
    Fun(Arc<Type>, Arc<[Type]>),
    /// `decltype(x)`
    Of(Arc<Ex>),
    /// A number given to a template.
    Number(Name),
    /// `T...`
    Pack(Arc<Type>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Path {
    /// `::a`
    pub global: bool,
    pub parts: Vec<(Name, Vec<Type>)>,
}

/// How a member is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Via {
    Dot,
    Arrow,
    Scope,
    Unsure,
}

/// A value, by how it was obtained.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ex {
    No,
    Lit(Op),
    /// A name no function around declares.
    Name(Name),
    /// `::a`
    Global(Name),
    This,
    Var(u32),
    Type(Arc<Type>),
    /// A value of this type.
    Made(Arc<Type>),
    Member(Arc<Ex>, Name, Via),
    /// `a<T>` that is not called.
    Given(Arc<Ex>, Arc<[Type]>),
    Site(u32),
    Deref(Arc<Ex>),
    Ref(Arc<Ex>),
    Index(Arc<Ex>, Arc<Ex>),
    /// What a loop over it yields.
    Elem(Arc<Ex>),
    /// Name `.1` of `auto [a, b]`.
    Part(Arc<Ex>, u16),
    Either(Arc<[Ex]>),
    Binary(Op, Arc<Ex>, Arc<Ex>),
    Lambda(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    File,
    Space,
    Class(u32),
    Function(u32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    pub place: Place,
    pub up: u32,
    /// `a.b.C`
    pub path: Name,
    /// Inside a namespace without a name.
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum What {
    Function(u32),
    Class(u32),
    /// The type, its parameters, and its number among the classes.
    Alias(Arc<Type>, Arc<[Name]>, u32),
    Var(u32),
    /// `#define a b`
    Macro(u32),
    Space,
    /// A type parameter.
    Param,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub scope: u32,
    pub name: Name,
    pub what: What,
}

/// `using namespace a.b` (name `*`), `using a::b`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Using {
    pub scope: u32,
    pub path: Name,
    pub name: Name,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Var {
    pub scope: u32,
    pub ty: Type,
    pub value: Ex,
    /// `static` in a file, and the like.
    pub local: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Func {
    /// Its own scope; the one around is `up`.
    pub scope: u32,
    pub vars: Vec<Name>,
    /// Variables of the parameters.
    pub params: Vec<u32>,
    /// Parameters a call may leave out.
    pub presets: u16,
    pub ret: Type,
    /// Values returned, kept when the type is not written.
    pub returns: Vec<Ex>,
    pub constant: bool,
    /// `f() &&`: only of what is about to go.
    pub moved: bool,
    pub overrides: bool,
    pub deleted: bool,
    /// `template <>`
    pub special: bool,
    /// `A.B` of `A::B::f`
    pub owner: Option<Name>,
    /// `Fixture` of `TEST_F(Fixture, name)`
    pub host: Option<Name>,
    /// A lambda given to call `.0` as argument `.1`.
    pub passed: Option<(u32, u16)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Class {
    pub scope: u32,
    pub vars: Vec<Name>,
    pub bases: Vec<Type>,
    /// `struct hash<Foo>`, `template <> struct A<int>`
    pub special: bool,
    /// Only announced: `class A;`
    pub forward: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub callee: Ex,
    /// `f<T>(…)`
    pub types: Vec<Type>,
    pub args: Vec<Ex>,
    pub scope: u32,
    /// `new T(…)` and `T a(…)`: a class is meant.
    pub builds: bool,
    /// `new`: the result is a pointer.
    pub heap: bool,
    /// The arguments hold `xs...`.
    pub open: bool,
}

/// A macro used where it may write functions: `KHASH_INIT(str, int)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub name: Name,
    pub args: Vec<Name>,
    /// The macro it is written in.
    pub inside: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    /// Path as written, and whether between `<>`.
    pub includes: Vec<(Name, bool)>,
    pub scopes: Vec<Scope>,
    pub names: Vec<Named>,
    pub usings: Vec<Using>,
    pub vars: Vec<Var>,
    /// One per function, class and call of the unit.
    pub functions: Vec<Func>,
    pub classes: Vec<Class>,
    pub sites: Vec<Site>,
    pub stamps: Vec<Stamp>,
}

impl Type {
    /// This type with `base` in place of its only name.
    pub fn over(self, base: &Self) -> Self {
        let on = |t: Arc<Self>| Arc::new((*t).clone().over(base));
        match self {
            Self::Named(_) => base.clone(),
            Self::Const(t) => Self::Const(on(t)),
            Self::Ref(t, r) => Self::Ref(on(t), r),
            Self::Ptr(t) => Self::Ptr(on(t)),
            Self::Fun(t, p) => Self::Fun(on(t), p),
            other => other,
        }
    }
}

const QUALIFIERS: [&str; 16] = [
    "typename",
    "struct",
    "class",
    "union",
    "enum",
    "volatile",
    "constexpr",
    "restrict",
    "register",
    "inline",
    "static",
    "extern",
    "mutable",
    "_Atomic",
    "__restrict",
    "__restrict__",
];

const PRIMITIVES: [&str; 22] = [
    "void",
    "bool",
    "_Bool",
    "char",
    "wchar_t",
    "char8_t",
    "char16_t",
    "char32_t",
    "short",
    "int",
    "long",
    "signed",
    "unsigned",
    "float",
    "double",
    "__int128",
    "__int64",
    "size_t",
    "ssize_t",
    "ptrdiff_t",
    "intptr_t",
    "nullptr_t",
];

/// Reads the text of a `Type` node.
pub struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: u32,
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            at: 0,
            depth: 0,
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn space(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, token: &str) -> bool {
        self.space();
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn word(&mut self) -> Option<&'a str> {
        self.space();
        let rest = self.rest();
        let end = rest
            .find(|c: char| c != '_' && c != '$' && !c.is_alphanumeric())
            .unwrap_or(rest.len());
        if end == 0 || rest.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        self.at += end;
        Some(&rest[..end])
    }

    fn peek(&mut self) -> Option<&'a str> {
        let at = self.at;
        let word = self.word();
        self.at = at;
        word
    }

    /// Skips to the `close` of an `open` just passed.
    fn skip(&mut self, open: u8, close: u8) {
        let mut depth = 1;
        for (i, b) in self.rest().bytes().enumerate() {
            if b == open {
                depth += 1;
            } else if b == close {
                depth -= 1;
                if depth == 0 {
                    self.at += i + 1;
                    return;
                }
            }
        }
        self.at = self.text.len();
    }

    pub fn whole(&mut self) -> Type {
        self.depth += 1;
        let out = if self.depth > 24 {
            Type::No
        } else {
            self.read()
        };
        self.depth -= 1;
        out
    }

    fn read(&mut self) -> Type {
        let mut fixed = false;
        let mut words: Vec<&str> = Vec::new();
        let mut base = None;
        loop {
            let Some(word) = self.peek() else {
                if base.is_none() && words.is_empty() && self.rest().starts_with("::") {
                    base = Some(self.path());
                    continue;
                }
                break;
            };
            if word == "const" {
                self.word();
                fixed = true;
            } else if QUALIFIERS.contains(&word) && !self.scoped(word) {
                self.word();
            } else if base.is_none() && PRIMITIVES.contains(&word) && !self.scoped(word) {
                self.word();
                words.push(word);
            } else if base.is_none() && words.is_empty() {
                base = Some(match word {
                    "auto" | "__auto_type" => {
                        self.word();
                        Type::Auto
                    }
                    "decltype" | "typeof" | "__typeof__" | "__typeof" => {
                        self.word();
                        if self.eat("(") {
                            self.skip(b'(', b')');
                        }
                        Type::No
                    }
                    _ => self.path(),
                });
            } else {
                break;
            }
        }
        let mut out = match base {
            Some(base) => base,
            None if words.is_empty() => Type::No,
            None => Type::Named(Arc::new(Path {
                global: false,
                parts: vec![(primitive(&words).into(), Vec::new())],
            })),
        };
        if fixed {
            out = Type::Const(out.into());
        }
        self.suffix(out)
    }

    /// Is this word the start of `word::`?
    fn scoped(&self, word: &str) -> bool {
        self.rest().trim_start()[word.len()..].starts_with("::")
    }

    pub fn path(&mut self) -> Type {
        let global = self.eat("::");
        let mut parts = Vec::new();
        loop {
            self.eat("template ");
            self.eat("~");
            let Some(word) = self.word() else { break };
            if word == "typename" || word == "template" {
                continue;
            }
            let args = if self.eat("<") {
                self.args()
            } else {
                Vec::new()
            };
            parts.push((word.into(), args));
            if !self.eat("::") {
                break;
            }
        }
        if parts.is_empty() {
            return Type::No;
        }
        Type::Named(Arc::new(Path { global, parts }))
    }

    fn args(&mut self) -> Vec<Type> {
        let mut out = Vec::new();
        loop {
            self.space();
            if self.eat(">") || self.rest().is_empty() {
                return out;
            }
            let from = self.at;
            let mut ty = match self.peek() {
                Some("sizeof" | "true" | "false" | "alignof" | "noexcept") | None
                    if !self.rest().starts_with("::") =>
                {
                    Type::No
                }
                _ => self.whole(),
            };
            ty = held(ty, &self.text[from..self.at]);
            self.space();
            if self.eat("...") {
                ty = Type::Pack(ty.into());
            }
            if !matches!(
                self.rest().trim_start().as_bytes().first(),
                Some(b',' | b'>') | None
            ) || ty == Type::No
            {
                self.at = from;
                self.expression();
                ty = Type::Number(self.text[from..self.at].trim().into());
            }
            out.push(ty);
            self.eat(",");
        }
    }

    /// Skips an expression given to a template.
    fn expression(&mut self) {
        let mut depth = 0;
        let mut angles = 0;
        let mut before = b' ';
        for (i, b) in self.rest().bytes().enumerate() {
            let last = std::mem::replace(&mut before, b);
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                // `limits<int>::max() + 1`
                b'<' if last == b'_' || last.is_ascii_alphanumeric() => angles += 1,
                b'>' if angles > 0 => angles -= 1,
                b',' | b'>' if depth == 0 && angles == 0 => {
                    self.at += i;
                    return;
                }
                _ => {}
            }
        }
        self.at = self.text.len();
    }

    fn suffix(&mut self, mut out: Type) -> Type {
        loop {
            self.space();
            if self.eat("&&") {
                out = Type::Ref(out.into(), true);
            } else if self.eat("&") {
                out = Type::Ref(out.into(), false);
            } else if self.eat("*") || self.eat("^") {
                out = Type::Ptr(out.into());
            } else if self.eat("[") {
                self.skip(b'[', b']');
                out = Type::Ptr(out.into());
            } else if self.rest().starts_with('(') {
                self.at += 1;
                let from = self.at;
                let member = self.peek().is_some() && {
                    self.path();
                    self.rest().starts_with("::*") || self.rest().starts_with('*')
                };
                self.at = from;
                self.space();
                if member || self.rest().starts_with(['*', '&', '^']) {
                    self.skip(b'(', b')');
                    let inside = &self.text[from..self.at.saturating_sub(1).max(from)];
                    let inside = inside.find(['*', '&', '^']).map_or("", |i| &inside[i..]);
                    let after = self.suffix(out);
                    return Parser {
                        text: inside,
                        at: 0,
                        depth: self.depth + 1,
                    }
                    .suffix(after);
                }
                let params = self.params();
                out = Type::Fun(out.into(), params.into());
            } else {
                match self.peek() {
                    Some("const") => {
                        self.word();
                        out = Type::Const(out.into());
                    }
                    Some(w) if QUALIFIERS.contains(&w) || w == "noexcept" => {
                        self.word();
                    }
                    _ => return out,
                }
            }
        }
    }

    fn params(&mut self) -> Vec<Type> {
        let mut out = Vec::new();
        loop {
            self.space();
            if self.eat(")") || self.rest().is_empty() {
                return out;
            }
            let ty = self.whole();
            self.space();
            // A name, a default value.
            while !matches!(self.rest().as_bytes().first(), Some(b',' | b')') | None) {
                let step = self.rest().chars().next().map_or(1, char::len_utf8);
                self.at += step;
                match self.text.as_bytes()[self.at - step] {
                    b'(' => self.skip(b'(', b')'),
                    b'<' => self.skip(b'<', b'>'),
                    b'{' => self.skip(b'{', b'}'),
                    _ => {}
                }
            }
            out.push(ty);
            self.eat(",");
        }
    }
}

/// `unique_ptr<T[]>` gives a `T*` as `unique_ptr<T>` does.
pub fn held(ty: Type, text: &str) -> Type {
    match ty {
        Type::Ptr(inner) if text.trim_end().ends_with("[]") => (*inner).clone(),
        ty => ty,
    }
}

/// `unsigned long int` → `ulong`
fn primitive(words: &[&str]) -> &'static str {
    let has = |w: &str| words.contains(&w);
    let longs = words.iter().filter(|w| **w == "long").count();
    let plain = !has("unsigned");
    if has("void") {
        "void"
    } else if has("bool") || has("_Bool") {
        "bool"
    } else if has("char") {
        if plain {
            "char"
        } else {
            "uchar"
        }
    } else if has("wchar_t") || has("char8_t") || has("char16_t") || has("char32_t") {
        "wchar"
    } else if has("float") {
        "float"
    } else if has("double") {
        if longs == 0 {
            "double"
        } else {
            "longdouble"
        }
    } else if has("nullptr_t") {
        "null"
    } else if has("short") {
        if plain {
            "short"
        } else {
            "ushort"
        }
    } else if has("size_t") {
        "ulong"
    } else if longs == 2 || has("__int64") || has("__int128") {
        if plain {
            "longlong"
        } else {
            "ulonglong"
        }
    } else if longs == 1 || has("ssize_t") || has("ptrdiff_t") || has("intptr_t") {
        if plain {
            "long"
        } else {
            "ulong"
        }
    } else if plain {
        "int"
    } else {
        "uint"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(ty: &Type) -> String {
        match ty {
            Type::No => "?".into(),
            Type::Auto => "auto".into(),
            Type::Named(p) => {
                let parts: Vec<_> = p
                    .parts
                    .iter()
                    .map(|(n, a)| match a.is_empty() {
                        true => n.to_string(),
                        false => {
                            format!("{n}<{}>", a.iter().map(show).collect::<Vec<_>>().join(","))
                        }
                    })
                    .collect();
                format!("{}{}", if p.global { "::" } else { "" }, parts.join("::"))
            }
            Type::Local(n) => format!("#{n}"),
            Type::Const(t) => format!("const({})", show(t)),
            Type::Ref(t, _) => format!("{}&", show(t)),
            Type::Ptr(t) => format!("{}*", show(t)),
            Type::Fun(t, p) => format!(
                "{}({})",
                show(t),
                p.iter().map(show).collect::<Vec<_>>().join(",")
            ),
            Type::Of(_) => "of".into(),
            Type::Number(n) => format!("'{n}'"),
            Type::Pack(t) => format!("{}...", show(t)),
        }
    }

    #[test]
    fn types() {
        for (text, want) in [
            ("const K&", "const(K)&"),
            ("unsigned long int", "ulong"),
            ("const char*const", "const(const(char)*)"),
            (
                "std::map<const std::string,unsigned int>::iterator*",
                "std::map<const(std::string),uint>::iterator*",
            ),
            ("int(*)(int,char*)", "int(int,char*)*"),
            ("T(&)[3]", "T*&"),
            ("std::function<void(int)>", "std::function<void(int)>"),
            ("std::array<int,3>", "std::array<int,'3'>"),
            ("std::array<Foo,N+(1>0)>", "std::array<Foo,'N+(1>0)'>"),
            (
                "std::array<int,std::limits<int>::max()+1>",
                "std::array<int,'std::limits<int>::max()+1'>",
            ),
            ("typename T::x", "T::x"),
            ("::a::b", "::a::b"),
            ("std::tuple<Ts...>&&", "std::tuple<Ts...>&"),
            ("Foo<Bar<int>>", "Foo<Bar<int>>"),
            ("int(*[])(int)", "int(int)**"),
        ] {
            assert_eq!(show(&Parser::new(text).whole()), want, "{text}");
        }
    }
}
