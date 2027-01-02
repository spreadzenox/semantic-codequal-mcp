//! `.rbs`, the signatures of Ruby, straight to a [`Unit`]: Ruby has no syntax
//! for a type, so no Ruby source could carry them.
//!
//! Conventions shared with `read`: a keyword parameter is named `key:`, a block
//! `&` (`&?` when it may be left out), and the default value of a block is the
//! `self` it runs with.
use crate::unit::*;
use sci_uast::{flag, Lang, Op};

const MAX_DEPTH: u32 = 60;

pub fn read(path: &str, source: &str) -> Unit {
    let mut p = Parser {
        s: source,
        b: source.as_bytes(),
        at: 0,
        vars: Vec::new(),
        class: None,
        depth: 0,
        unit: Unit::new(Lang::Ruby, path, "", true),
    };
    p.declarations();
    p.unit
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    at: usize,
    /// Type parameters in reach.
    vars: Vec<Name>,
    class: Option<u32>,
    depth: u32,
    unit: Unit,
}

fn word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// The parts of a function type.
#[derive(Default)]
struct Signature {
    params: Vec<ParamDecl>,
    ret: Option<Ex>,
    this: Option<Ex>,
}

fn plain(name: &str, ty: Option<Ex>) -> ParamDecl {
    ParamDecl { ty, ..ParamDecl::new(name.into()) }
}

impl<'a> Parser<'a> {
    fn blank(&mut self) {
        loop {
            match self.b.get(self.at) {
                Some(c) if c.is_ascii_whitespace() => self.at += 1,
                Some(b'#') => self.line(),
                Some(b'%') if self.b.get(self.at + 1) == Some(&b'a') => {
                    // An annotation, `%a{…}`.
                    let close = match self.b.get(self.at + 2) {
                        Some(b'(') => b')',
                        Some(b'[') => b']',
                        Some(b'<') => b'>',
                        Some(b'|') => b'|',
                        _ => b'}',
                    };
                    self.at += 3;
                    while self.at < self.b.len() && self.b[self.at] != close {
                        self.at += 1;
                    }
                    self.at += 1;
                }
                _ => return,
            }
        }
    }

    fn line(&mut self) {
        while self.at < self.b.len() && self.b[self.at] != b'\n' {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> u8 {
        self.blank();
        self.b.get(self.at).copied().unwrap_or(0)
    }

    fn eat(&mut self, sign: &str) -> bool {
        self.blank();
        let yes = self.b[self.at.min(self.b.len())..].starts_with(sign.as_bytes());
        if yes {
            self.at += sign.len();
        }
        yes
    }

    fn ahead(&mut self) -> &'a str {
        self.blank();
        let start = self.at.min(self.b.len());
        let mut end = start;
        while end < self.b.len() && word_byte(self.b[end]) {
            end += 1;
        }
        self.s.get(start..end).unwrap_or("")
    }

    fn word(&mut self) -> &'a str {
        let word = self.ahead();
        self.at += word.len();
        word
    }

    /// `A::B`, `A::b`, `_Each`, dotted; `::A::B` starts with a dot.
    fn path(&mut self) -> String {
        let mut out = if self.eat("::") { ".".to_owned() } else { String::new() };
        out.push_str(self.word());
        while self.b[self.at.min(self.b.len())..].starts_with(b"::")
            && self.b.get(self.at + 2).is_some_and(|c| word_byte(*c))
        {
            self.at += 2;
            out.push('.');
            out.push_str(self.word());
        }
        out
    }

    fn named(&self, path: &str) -> Ex {
        let (from, path) = match path.strip_prefix('.') {
            Some(path) => (None, path),
            None => (self.class, path),
        };
        let mut parts = path.split('.');
        let first = parts.next().unwrap_or("");
        let mut ex = Ex::Within(from.unwrap_or(u32::MAX), first.into(), true);
        for part in parts {
            ex = Ex::Member(ex.into(), part.into());
        }
        ex
    }

    // Types.

    fn union(&mut self) -> Ex {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.at = self.b.len();
            return Ex::Unknown;
        }
        let mut parts = vec![self.simple()];
        loop {
            if self.eat("&") {
                self.simple();
            } else if self.peek() == b'|' {
                self.at += 1;
                parts.push(self.simple());
            } else {
                break;
            }
        }
        self.depth -= 1;
        // An interface next to a class: `Integer | _ToInt` is an Integer to us.
        if parts.iter().any(|p| *p != Ex::Unknown && *p != Ex::Lit(Op::Null)) {
            parts.retain(|p| *p != Ex::Unknown);
        }
        crate::read::or(parts)
    }

    fn simple(&mut self) -> Ex {
        let mut out = self.base();
        while self.b.get(self.at) == Some(&b'?') {
            self.at += 1;
            if out != Ex::Unknown {
                out = crate::read::or(vec![out, Ex::Lit(Op::Null)]);
            }
        }
        out
    }

    fn types(&mut self, close: &str) -> Vec<Ex> {
        let mut out = Vec::new();
        while self.at < self.b.len() && !self.eat(close) {
            let before = self.at;
            out.push(self.union());
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
        out
    }

    fn base(&mut self) -> Ex {
        match self.peek() {
            b'(' => {
                self.at += 1;
                let out = self.union();
                self.eat(")");
                out
            }
            b'[' => {
                self.at += 1;
                Ex::Tuple(self.types("]").into())
            }
            b'{' => {
                self.at += 1;
                self.record()
            }
            b'^' => {
                self.at += 1;
                let sig = self.signature();
                callable(&sig)
            }
            b':' if self.b.get(self.at + 1) != Some(&b':') => {
                self.at += 1;
                if self.b.get(self.at) == Some(&b'"') {
                    self.string(b'"');
                } else {
                    while self.b.get(self.at).is_some_and(|c| word_byte(*c) || b"?!=".contains(c)) {
                        self.at += 1;
                    }
                }
                Ex::Lit(Op::Symbol)
            }
            c @ (b'"' | b'\'') => {
                self.string(c);
                Ex::Lit(Op::Str)
            }
            c if c.is_ascii_digit() || c == b'-' => {
                self.at += 1;
                while self.b.get(self.at).is_some_and(|c| word_byte(*c)) {
                    self.at += 1;
                }
                Ex::Lit(Op::Int)
            }
            c if word_byte(c) || c == b':' => self.name(),
            _ => {
                self.at += 1;
                Ex::Unknown
            }
        }
    }

    fn string(&mut self, quote: u8) {
        self.at += 1;
        while self.at < self.b.len() && self.b[self.at] != quote {
            self.at += 1 + usize::from(self.b[self.at] == b'\\');
        }
        self.at += 1;
    }

    fn record(&mut self) -> Ex {
        let mut values = Vec::new();
        while self.at < self.b.len() && !self.eat("}") {
            let before = self.at;
            self.eat("?");
            // `key: T`, `"key" => T`
            if !self.key() {
                self.base();
                self.eat("=>");
            }
            let ty = self.union();
            if !values.contains(&ty) {
                values.push(ty);
            }
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
        let values = crate::read::or(values);
        Ex::Seq(Op::MapOf, vec![Ex::Lit(Op::Symbol), values].into())
    }

    /// Eat `key:` if it is there.
    fn key(&mut self) -> bool {
        let start = self.at;
        let word = self.word();
        if !word.is_empty() {
            if self.b.get(self.at).is_some_and(|c| b"?!".contains(c)) && self.b.get(self.at + 1) == Some(&b':') {
                self.at += 1;
            }
            if self.b.get(self.at) == Some(&b':') && self.b.get(self.at + 1) != Some(&b':') {
                self.at += 1;
                return true;
            }
        }
        self.at = start;
        false
    }

    fn name(&mut self) -> Ex {
        let written = self.path();
        let path = written.trim_start_matches('.');
        let args = if self.b.get(self.at) == Some(&b'[') {
            self.at += 1;
            self.types("]")
        } else {
            Vec::new()
        };
        match (path, args.len()) {
            ("untyped" | "void" | "top" | "bot" | "boolish", _) => Ex::Unknown,
            ("nil", _) => Ex::Lit(Op::Null),
            ("bool" | "true" | "false", _) => Ex::Lit(Op::Bool),
            ("self", _) => Ex::Var("Self".into()),
            ("instance", _) => Ex::Var("Instance".into()),
            ("class", _) => Ex::Var("Class".into()),
            ("singleton", _) if self.eat("(") => {
                let path = self.path();
                self.eat(")");
                if self.b.get(self.at) == Some(&b'[') {
                    self.at += 1;
                    self.types("]");
                }
                self.named(&path)
            }
            ("string", 0) => Ex::Lit(Op::Str),
            ("int", 0) => Ex::Lit(Op::Int),
            ("Array" | "array", 1) => Ex::Seq(Op::ListOf, args.into()),
            ("Hash" | "hash", 2) => Ex::Seq(Op::MapOf, args.into()),
            ("range", 1) => Ex::Inst(self.named("Range").into(), args.into()),
            _ if self.vars.iter().any(|v| **v == *path) => Ex::Var(path.into()),
            // What an interface asks for is not what is called.
            _ if path.rsplit('.').next().is_some_and(|l| l.starts_with('_') && l != "_Each") => Ex::Unknown,
            _ => Ex::Inst(self.named(&written).into(), args.into()),
        }
    }

    /// `[T, out U < V] (params) [self: X] { block } -> R`
    fn signature(&mut self) -> Signature {
        let mut out = Signature::default();
        if self.eat("(") {
            self.params(&mut out.params);
        }
        if self.eat("[") {
            self.word();
            self.eat(":");
            out.this = Some(self.union());
            self.eat("]");
        }
        let optional = self.eat("?{");
        if optional || self.eat("{") {
            let block = self.signature();
            self.eat("}");
            let mut param = plain(if optional { "&?" } else { "&" }, Some(callable(&block)));
            param.default = block.this;
            out.params.push(param);
        }
        if self.eat("->") {
            out.ret = Some(self.simple());
        }
        out
    }

    fn params(&mut self, out: &mut Vec<ParamDecl>) {
        while self.at < self.b.len() && !self.eat(")") {
            let before = self.at;
            let keywords = self.eat("**");
            let variadic = keywords || self.eat("*");
            let optional = !variadic && self.eat("?");
            if optional && self.peek() == b')' {
                // `(?)`: anything goes.
                out.push(ParamDecl {
                    variadic: true,
                    ..plain("*", None)
                });
                continue;
            }
            self.blank();
            let start = self.at;
            let key = !variadic && self.key();
            let mut name = if key { self.s[start..self.at].to_owned() } else { String::new() };
            let ty = self.union();
            if !key {
                if self.eat("`") {
                    name = self.word().to_owned();
                    self.eat("`");
                } else {
                    name = self.word().to_owned();
                }
            }
            out.push(ParamDecl {
                default: optional.then_some(Ex::Unknown),
                variadic,
                keywords,
                ..plain(&name, Some(ty))
            });
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
    }

    fn type_params(&mut self) -> Vec<Name> {
        let mut out = Vec::new();
        if !self.eat("[") {
            return out;
        }
        while self.at < self.b.len() && !self.eat("]") {
            let before = self.at;
            let word = self.word();
            match word {
                "out" | "in" | "unchecked" => continue,
                _ if self.eat("<") || self.eat("=") => {
                    out.push(word.into());
                    self.vars.push(word.into());
                    self.union();
                    if self.eat("=") {
                        self.union();
                    }
                }
                "" => {}
                _ => {
                    out.push(word.into());
                    self.vars.push(word.into());
                }
            }
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
        out
    }

    // Declarations.

    fn declarations(&mut self) {
        while self.peek() != 0 {
            let start = self.at;
            let word = self.ahead();
            match word {
                "class" | "module" | "interface" => {
                    self.at += word.len();
                    self.class(word, start);
                }
                "end" => {
                    self.at += 3;
                    if self.class.is_some() {
                        return;
                    }
                }
                "def" => self.method(start),
                "attr_reader" | "attr_writer" | "attr_accessor" => self.attribute(word, start),
                "include" | "extend" | "prepend" => {
                    self.at += word.len();
                    let how = match word {
                        "include" => Mix::Include,
                        "extend" => Mix::Extend,
                        _ => Mix::Prepend,
                    };
                    let path = self.path();
                    let args = if self.b.get(self.at) == Some(&b'[') {
                        self.at += 1;
                        self.types("]")
                    } else {
                        Vec::new()
                    };
                    let ex = Ex::Inst(self.named(&path).into(), args.into());
                    if let Some(c) = self.class {
                        self.unit.classes[c as usize].mixed.push((how, ex));
                    }
                }
                "alias" => self.alias(start),
                "type" => {
                    self.at += 4;
                    let name = self.path().trim_start_matches('.').to_owned();
                    let depth = self.vars.len();
                    self.type_params();
                    self.eat("=");
                    let ty = self.union();
                    self.vars.truncate(depth);
                    self.export(&name, ty);
                }
                "public" | "private" => {
                    self.at += word.len();
                }
                "use" => self.line(),
                "self" => self.line(),
                "" => {
                    // `@x: T`, `@@x: T`, `$x: T`
                    let sigil = self.b[self.at];
                    self.at += 1;
                    if sigil == b'$' {
                        let name = format!("${}", self.word());
                        self.eat(":");
                        let ty = self.union();
                        self.unit.exports.push((name.into(), ty));
                    } else if sigil == b'@' {
                        self.eat("@");
                        let name = self.s[start..self.at].to_owned() + self.word();
                        self.eat(":");
                        let ty = self.union();
                        self.field(&name, ty);
                    }
                }
                _ if word.starts_with(char::is_uppercase) => {
                    let name = self.path().trim_start_matches('.').to_owned();
                    if self.eat(":") {
                        let ty = self.union();
                        self.export(&name, ty);
                    }
                }
                _ => self.at += word.len(),
            }
        }
    }

    fn field(&mut self, name: &str, ty: Ex) {
        if let Some(c) = self.class {
            self.unit.classes[c as usize].fields.push((name.into(), ty));
        }
    }

    fn inside(&self, name: &str) -> Name {
        match self.class {
            Some(c) => format!("{}.{name}", self.unit.classes[c as usize].path).into(),
            None => name.into(),
        }
    }

    fn export(&mut self, name: &str, ty: Ex) {
        let full = self.inside(name);
        self.unit.exports.push((full, ty));
    }

    fn class(&mut self, word: &str, start: usize) {
        let name = self.path().trim_start_matches('.').to_owned();
        let depth = self.vars.len();
        let vars = self.type_params();
        if self.eat("=") {
            let other = self.path();
            let ex = self.named(&other);
            self.vars.truncate(depth);
            return self.export(&name, ex);
        }
        let mut bases = Vec::new();
        if word == "class" && self.eat("<") {
            bases.push(self.base());
        } else if word == "module" && self.eat(":") {
            // What it is mixed into.
            loop {
                self.base();
                if !self.eat(",") {
                    break;
                }
            }
        }
        let index = self.unit.classes.len() as u32;
        let op = match word {
            "class" => Op::Struct,
            "module" => Op::Namespace,
            _ => Op::Interface,
        };
        let last = name.rsplit('.').next().unwrap_or("").into();
        let decl = ClassDecl {
            bases,
            vars,
            ..ClassDecl::new(last, self.inside(&name), start as u32, (start as u32, self.at as u32), op, self.class)
        };
        self.unit.classes.push(decl);
        let outer = self.class.replace(index);
        self.declarations();
        self.class = outer;
        self.vars.truncate(depth);
    }

    fn push(&mut self, name: &str, class: bool, sig: Signature, start: usize) {
        let owner = self.class.map_or(Owner::None, Owner::Class);
        let (at, span) = (start as u32, (start as u32, self.at as u32));
        self.unit.functions.push(FnDecl {
            flags: flag::DECLARATION | if class { flag::STATIC } else { 0 },
            receiver: if class { Receiver::Class } else { Receiver::Object },
            params: sig.params,
            ret: sig.ret.unwrap_or(Ex::Unknown),
            annotated: true,
            ..FnDecl::new(name.into(), self.inside(name), at, span, owner)
        });
    }

    fn method(&mut self, start: usize) {
        self.at += 3;
        self.blank();
        let from = self.at;
        while self.at < self.b.len() && self.b[self.at] != b':' {
            self.at += 1;
        }
        let written = self.s.get(from..self.at).unwrap_or("").trim();
        self.at += 1;
        let (class, both, name) = match (written.strip_prefix("self."), written.strip_prefix("self?.")) {
            (Some(name), _) => (true, false, name),
            (_, Some(name)) => (true, true, name),
            _ => (false, false, written),
        };
        let name = name.trim_matches('`').to_owned();
        let name = if name.is_empty() { "`" } else { &name };
        loop {
            if self.eat("...") {
                // The other overloads are elsewhere.
            } else {
                let depth = self.vars.len();
                self.type_params();
                let sig = self.signature();
                self.vars.truncate(depth);
                if both {
                    let twin = Signature {
                        params: sig.params.clone(),
                        ret: sig.ret.clone(),
                        this: None,
                    };
                    self.push(name, false, twin, start);
                }
                self.push(name, class, sig, start);
            }
            if self.peek() != b'|' {
                break;
            }
            self.at += 1;
        }
    }

    fn attribute(&mut self, word: &str, start: usize) {
        self.at += word.len();
        self.blank();
        let class = self.b[self.at..].starts_with(b"self.");
        if class {
            self.at += 5;
        }
        let from = self.at;
        self.word();
        if self.b.get(self.at).is_some_and(|c| b"?!".contains(c)) {
            self.at += 1;
        }
        let name = self.s.get(from..self.at).unwrap_or("").to_owned();
        if self.eat("(") {
            while self.at < self.b.len() && !self.eat(")") {
                self.at += 1;
            }
        }
        self.eat(":");
        let ty = self.union();
        if word != "attr_writer" {
            let sig = Signature {
                ret: Some(ty.clone()),
                ..Signature::default()
            };
            self.push(&name, class, sig, start);
        }
        if word != "attr_reader" {
            let sig = Signature {
                params: vec![plain("value", Some(ty.clone()))],
                ret: Some(ty),
                this: None,
            };
            self.push(&format!("{name}="), class, sig, start);
        }
    }

    fn alias(&mut self, start: usize) {
        self.at += 5;
        let mut names = Vec::new();
        for _ in 0..2 {
            self.blank();
            let from = self.at;
            while self.b.get(self.at).is_some_and(|c| !c.is_ascii_whitespace()) {
                self.at += 1;
            }
            names.push(self.s.get(from..self.at).unwrap_or(""));
        }
        let class = names[0].starts_with("self.");
        let bare = |n: &'a str| n.strip_prefix("self.").unwrap_or(n).trim_matches('`');
        let sig = Signature {
            ret: Some(Ex::Symbol(bare(names[1]).into())),
            ..Signature::default()
        };
        self.push(bare(names[0]), class, sig, start);
        self.unit.functions.last_mut().expect("just pushed").flags |= ALIAS;
    }
}

fn callable(sig: &Signature) -> Ex {
    let params = sig
        .params
        .iter()
        .filter(|p| !p.name.starts_with('&') && !p.name.ends_with(':'))
        .map(|p| p.ty.clone().unwrap_or(Ex::Unknown))
        .collect();
    Ex::Callable(params, sig.ret.clone().unwrap_or(Ex::Unknown).into())
}
