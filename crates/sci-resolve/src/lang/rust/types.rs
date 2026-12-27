//! Reads types, paths and headers from the source text.
use super::hir::{Generic, Generics, Path, Seg, Written};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tok<'a> {
    Word(&'a str),
    Life,
    /// A literal.
    Value,
    Sign(&'a str),
}

const DEEP: u32 = 60;

pub fn tokens(text: &str) -> Vec<Tok<'_>> {
    spans(text).into_iter().map(|t| t.0).collect()
}

/// The tokens, and where each one starts and ends.
pub fn spans(text: &str) -> Vec<(Tok<'_>, usize, usize)> {
    let b = text.as_bytes();
    let mut out: Vec<(Tok<'_>, usize, usize)> = Vec::new();
    let mut i = 0;
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    while i < b.len() {
        let (c, from) = (b[i], i);
        let rest = &text[i..];
        let mut push = |t| out.push((t, from, 0));
        if c.is_ascii_whitespace() {
            i += 1;
        } else if rest.starts_with("//") {
            i += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            i += rest.find("*/").map_or(rest.len(), |e| e + 2);
        } else if c == b'\'' {
            // `'a` or `'x'`
            let end = (i + 1..b.len()).find(|j| !word(b[*j])).unwrap_or(b.len());
            if b.get(end) == Some(&b'\'') {
                push(Tok::Value);
                i = end + 1;
            } else if b.get(i + 1) == Some(&b'\\') {
                let end = (i + 3..b.len()).find(|j| b[*j] == b'\'');
                push(Tok::Value);
                i = end.map_or(b.len(), |e| e + 1);
            } else {
                push(Tok::Life);
                i = end.max(i + 1);
            }
        } else if c == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += 1 + usize::from(b[i] == b'\\');
            }
            i = (i + 1).min(b.len());
            while !text.is_char_boundary(i) {
                i += 1;
            }
            push(Tok::Value);
        } else if rest.starts_with("r#") && b.get(i + 2).is_some_and(|c| word(*c)) {
            let end = (i + 2..b.len()).find(|j| !word(b[*j])).unwrap_or(b.len());
            push(Tok::Word(&text[i + 2..end]));
            i = end;
        } else if word(c) {
            let end = (i..b.len()).find(|j| !word(b[*j])).unwrap_or(b.len());
            push(if c.is_ascii_digit() {
                Tok::Value
            } else {
                Tok::Word(&text[i..end])
            });
            i = end;
        } else {
            let two = ["->", "::", "=>", "..", "=="]
                .iter()
                .any(|s| rest.starts_with(s));
            let len = if two { 2 } else { 1 };
            push(Tok::Sign(&text[i..i + len]));
            i += len;
        }
        if let Some(last) = out.last_mut().filter(|t| t.2 == 0) {
            last.2 = i;
        }
    }
    out
}

pub struct Parser<'a> {
    toks: Vec<Tok<'a>>,
    /// `?Sized` was among the last bounds.
    unsized_: bool,
    at: usize,
    deep: u32,
}

/// The parts of `fn f<T>(x: A) -> B where …`, `impl<T> A for B where …`, ….
#[derive(Default)]
pub struct Header {
    pub generics: Generics,
    pub params: Vec<Written>,
    pub method: bool,
    pub ret: Option<Written>,
    pub bounds: Vec<Path>,
    pub of: Option<Path>,
    pub target: Option<Written>,
    pub value: Option<Written>,
}

pub fn ty(text: &str) -> Written {
    Parser::new(text).ty()
}

pub fn path(text: &str) -> Path {
    Parser::new(text).path()
}

fn receiver(mutable: Option<bool>) -> Written {
    let this = Written::Path(Box::new(Path::name("Self")));
    match mutable {
        Some(m) => Written::Ref(m, Box::new(this)),
        None => this,
    }
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            toks: tokens(text),
            unsized_: false,
            at: 0,
            deep: 0,
        }
    }

    fn peek(&self) -> Option<Tok<'a>> {
        self.toks.get(self.at).copied()
    }

    fn is(&self, sign: &str) -> bool {
        matches!(self.peek(), Some(Tok::Sign(s)) if s == sign)
    }

    fn eat(&mut self, sign: &str) -> bool {
        let yes = self.is(sign);
        self.at += usize::from(yes);
        yes
    }

    fn word(&mut self, word: &str) -> bool {
        let yes = self.peek() == Some(Tok::Word(word));
        self.at += usize::from(yes);
        yes
    }

    /// Past the bracket that opens here.
    fn skip(&mut self) {
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            self.at += 1;
            match t {
                Tok::Sign("(" | "[" | "{" | "<") => depth += 1,
                Tok::Sign(")" | "]" | "}" | ">") => depth -= 1,
                _ => {}
            }
            if depth <= 0 {
                return;
            }
        }
    }

    /// To the next of `signs` outside brackets.
    fn until(&mut self, signs: &[&str]) {
        while let Some(t) = self.peek() {
            match t {
                Tok::Sign(s) if signs.contains(&s) => return,
                Tok::Sign("(" | "[" | "{" | "<") => self.skip(),
                Tok::Sign(")" | "]" | "}") => return,
                _ => self.at += 1,
            }
        }
    }

    pub fn ty(&mut self) -> Written {
        self.deep += 1;
        if self.deep > DEEP {
            self.at = self.toks.len();
            return Written::Any;
        }
        let out = self.one();
        self.deep -= 1;
        out
    }

    fn one(&mut self) -> Written {
        let boxed = |t| Box::new(t);
        if self.eat("&") {
            // `&&T` is two signs.
            if self.peek() == Some(Tok::Life) {
                self.at += 1;
            }
            let mutable = self.word("mut");
            return Written::Ref(mutable, boxed(self.ty()));
        }
        if self.eat("*") {
            let mutable = self.word("mut");
            self.word("const");
            return Written::Ptr(mutable, boxed(self.ty()));
        }
        if self.eat("!") {
            return Written::Never;
        }
        if self.eat("(") {
            let (mut parts, mut comma) = (Vec::new(), false);
            while self.peek().is_some() && !self.eat(")") {
                let before = self.at;
                parts.push(self.ty());
                self.until(&[","]);
                comma = self.eat(",");
                if self.at == before {
                    self.at += 1;
                }
            }
            return if parts.len() == 1 && !comma {
                parts.remove(0)
            } else {
                Written::Tuple(parts)
            };
        }
        if self.eat("[") {
            let inner = self.ty();
            let array = self.eat(";");
            self.until(&[]);
            self.eat("]");
            return if array {
                Written::Array(boxed(inner))
            } else {
                Written::Slice(boxed(inner))
            };
        }
        if self.is("<") {
            return Written::Path(boxed_path(self.path()));
        }
        if self.is("::") || self.is("$") {
            return Written::Path(boxed_path(self.path()));
        }
        match self.peek() {
            Some(Tok::Word("_")) => {
                self.at += 1;
                Written::Any
            }
            Some(Tok::Word("dyn")) => {
                self.at += 1;
                Written::Dyn(self.bounds())
            }
            Some(Tok::Word("impl")) => {
                self.at += 1;
                Written::Impl(self.bounds())
            }
            Some(Tok::Word("for")) => {
                self.at += 1;
                self.skip();
                self.ty()
            }
            Some(Tok::Word("unsafe")) => {
                self.at += 1;
                self.ty()
            }
            Some(Tok::Word("extern")) => {
                self.at += 1;
                if self.peek() == Some(Tok::Value) {
                    self.at += 1;
                }
                self.ty()
            }
            Some(Tok::Word("fn")) => {
                self.at += 1;
                self.eat("(");
                let mut params = Vec::new();
                while self.peek().is_some() && !self.eat(")") {
                    let before = self.at;
                    // `name: T`
                    if matches!(self.toks.get(self.at + 1), Some(Tok::Sign(":"))) {
                        self.at += 2;
                    }
                    if self.eat("..") {
                        self.eat(".");
                    } else {
                        params.push(self.ty());
                    }
                    self.until(&[","]);
                    self.eat(",");
                    if self.at == before {
                        self.at += 1;
                    }
                }
                let ret = if self.eat("->") {
                    self.ty()
                } else {
                    Written::Tuple(vec![])
                };
                Written::Fn(params, boxed(ret))
            }
            Some(Tok::Word(_)) => {
                let path = self.path();
                if self.eat("!") {
                    self.skip();
                    return Written::Any;
                }
                Written::Path(boxed_path(path))
            }
            Some(Tok::Sign("{")) => {
                self.skip();
                Written::Any
            }
            // `$t`, `-1`
            Some(Tok::Sign("$" | "-")) => {
                self.at += 2;
                Written::Any
            }
            Some(Tok::Value) => {
                self.at += 1;
                Written::Any
            }
            _ => Written::Any,
        }
    }

    /// `A + B + 'a + ?Sized`: the traits only.
    pub fn bounds(&mut self) -> Vec<Path> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::Life) => self.at += 1,
                Some(Tok::Sign("?")) => {
                    self.at += 1;
                    self.path();
                    self.unsized_ = true;
                }
                Some(Tok::Sign("(")) => {
                    self.at += 1;
                    out.extend(self.bounds());
                    self.until(&[]);
                    self.eat(")");
                }
                Some(Tok::Sign("~")) => {
                    self.at += 1;
                    self.word("const");
                    continue;
                }
                Some(Tok::Word("const" | "async")) => {
                    self.at += 1;
                    continue;
                }
                Some(Tok::Word("for")) => {
                    self.at += 1;
                    self.skip();
                    continue;
                }
                Some(Tok::Word("use")) => {
                    self.at += 1;
                    self.skip();
                }
                Some(Tok::Word(_) | Tok::Sign("::" | "<")) => {
                    let path = self.path();
                    // How `core` writes `?Sized` today.
                    self.unsized_ |= matches!(path.last(), "PointeeSized" | "MetaSized");
                    if !path.segs.is_empty() {
                        out.push(path);
                    }
                }
                _ => return out,
            }
            if !self.eat("+") {
                return out;
            }
        }
    }

    pub fn path(&mut self) -> Path {
        let mut out = Path::default();
        if self.eat("<") {
            let of = self.ty();
            let mut upto = 0;
            if self.word("as") {
                let of = self.path();
                upto = of.segs.len() as u16;
                out.global = of.global;
                out.segs = of.segs;
            }
            self.until(&[">"]);
            self.eat(">");
            out.of = Some(Box::new((of, upto)));
            if !self.eat("::") {
                return out;
            }
        } else {
            out.global = self.eat("::");
        }
        loop {
            // `$crate::x`
            let macro_name = self.eat("$");
            let Some(Tok::Word(name)) = self.peek() else {
                return out;
            };
            self.at += 1;
            let name = if macro_name && name != "crate" {
                format!("${name}").into()
            } else {
                name.into()
            };
            let mut seg = Seg {
                name,
                ..Seg::default()
            };
            if self.is("<") {
                self.args(&mut seg);
            } else if self.is("(")
                && matches!(
                    &*seg.name,
                    "Fn" | "FnMut" | "FnOnce" | "AsyncFn" | "AsyncFnMut" | "AsyncFnOnce"
                )
            {
                let inputs = match self.ty() {
                    Written::Tuple(many) => many,
                    one => vec![one],
                };
                seg.args = vec![Written::Tuple(inputs)];
                let ret = if self.eat("->") {
                    self.ty()
                } else {
                    Written::Tuple(vec![])
                };
                seg.binds.push(("Output".into(), ret));
                seg.call = true;
            }
            let mut more = self.eat("::");
            if more && self.is("<") {
                self.args(&mut seg);
                more = self.eat("::");
            }
            out.segs.push(seg);
            if !more {
                return out;
            }
        }
    }

    fn args(&mut self, seg: &mut Seg) {
        self.deep += 1;
        self.eat("<");
        if self.deep > DEEP {
            self.at = self.toks.len();
            return;
        }
        while self.peek().is_some() && !self.eat(">") {
            let before = self.at;
            match (self.peek(), self.toks.get(self.at + 1)) {
                (Some(Tok::Life), _) => self.at += 1,
                (Some(Tok::Word(name)), Some(Tok::Sign("="))) => {
                    self.at += 2;
                    let value = self.ty();
                    seg.binds.push((name.into(), value));
                }
                (Some(Tok::Word(name)), Some(Tok::Sign(":"))) => {
                    self.at += 2;
                    let bounds = self.bounds();
                    seg.binds.push((name.into(), Written::Impl(bounds)));
                }
                _ => {
                    let arg = self.ty();
                    seg.args.push(arg);
                }
            }
            self.until(&[",", ">"]);
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
        self.deep -= 1;
    }

    fn generics(&mut self, out: &mut Generics) {
        if !self.eat("<") {
            return;
        }
        while self.peek().is_some() && !self.eat(">") {
            let before = self.at;
            if self.eat("#") {
                self.skip();
                continue;
            }
            let constant = self.word("const");
            match self.peek() {
                Some(Tok::Word(name)) => {
                    self.at += 1;
                    let mut default = None;
                    self.unsized_ = false;
                    if self.eat(":") {
                        if constant {
                            self.ty();
                        } else {
                            let bounds = self.bounds();
                            if !bounds.is_empty() {
                                let of = Written::Path(Box::new(Path::name(name)));
                                out.bounds.push((of, bounds));
                            }
                        }
                    }
                    let sized = !std::mem::take(&mut self.unsized_);
                    if self.eat("=") {
                        default = Some(self.ty());
                    }
                    out.params.push(Generic {
                        name: name.into(),
                        constant,
                        sized,
                        default,
                    });
                }
                Some(Tok::Life) => self.at += 1,
                _ => {}
            }
            self.until(&[",", ">"]);
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
    }

    fn predicates(&mut self, out: &mut Generics) {
        if !self.word("where") {
            return;
        }
        while let Some(t) = self.peek() {
            match t {
                Tok::Sign("{" | ";" | "=") => return,
                Tok::Life => self.until(&[",", "{", ";"]),
                _ => {
                    let of = self.ty();
                    self.unsized_ = false;
                    if self.eat(":") {
                        let bounds = self.bounds();
                        if std::mem::take(&mut self.unsized_) {
                            if let Written::Path(p) = &of {
                                let of = out.params.iter_mut().find(|g| *g.name == *p.last());
                                of.into_iter().for_each(|g| g.sized = false);
                            }
                        }
                        if !bounds.is_empty() {
                            out.bounds.push((of, bounds));
                        }
                    }
                    self.until(&[",", "{", ";", "="]);
                }
            }
            if !self.eat(",") {
                return;
            }
        }
    }

    /// The declaration that starts with one of `words`.
    pub fn header(mut self, words: &[&str]) -> Header {
        let mut out = Header::default();
        let word = loop {
            match self.peek() {
                None => return out,
                Some(Tok::Word(w)) if words.contains(&w) => {
                    self.at += 1;
                    break w;
                }
                Some(Tok::Sign("#")) => {
                    self.at += 1;
                    self.eat("!");
                    self.skip();
                }
                Some(Tok::Sign("(")) => self.skip(),
                _ => self.at += 1,
            }
        };
        if word == "impl" {
            // `impl <T as A>::B { … }` is not written by anybody.
            self.generics(&mut out.generics);
            self.word("const");
            self.eat("!");
            let first = self.ty();
            if self.word("for") {
                out.target = Some(self.ty());
                if let Written::Path(p) = first {
                    out.of = Some(*p);
                }
            } else {
                out.target = Some(first);
            }
            self.predicates(&mut out.generics);
            return out;
        }
        // The name, `$name` in a macro.
        self.eat("$");
        self.at += 1;
        self.generics(&mut out.generics);
        if word == "fn" {
            if self.eat("(") {
                self.params(&mut out);
            }
            if self.eat("->") {
                out.ret = Some(self.ty());
            }
        } else {
            if self.is("(") {
                self.skip();
            }
            if self.eat(":") {
                out.bounds = self.bounds();
            }
        }
        self.predicates(&mut out.generics);
        if word == "type" && self.eat("=") {
            out.value = Some(self.ty());
        }
        out
    }

    fn params(&mut self, out: &mut Header) {
        while self.peek().is_some() && !self.eat(")") {
            let before = self.at;
            while self.eat("#") {
                self.skip();
            }
            let start = self.at;
            let by_ref = self.eat("&");
            if by_ref && self.peek() == Some(Tok::Life) {
                self.at += 1;
            }
            let mutable = self.word("mut");
            if self.word("self") {
                out.method = true;
                let typed = !by_ref && self.eat(":");
                out.params.push(if typed {
                    self.ty()
                } else {
                    receiver(by_ref.then_some(mutable))
                });
            } else {
                self.at = start;
                self.until(&[":", ","]);
                if self.eat(":") {
                    out.params.push(self.ty());
                } else if self.is(",") || self.at > start {
                    out.params.push(Written::Any);
                }
            }
            self.until(&[","]);
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
    }
}

fn boxed_path(path: Path) -> Box<Path> {
    Box::new(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(t: &Written) -> String {
        let list = |many: &[Written]| many.iter().map(show).collect::<Vec<_>>().join(",");
        let paths = |many: &[Path]| many.iter().map(path_text).collect::<Vec<_>>().join("+");
        match t {
            Written::Any => "_".into(),
            Written::Never => "!".into(),
            Written::Path(p) => path_text(p),
            Written::Ref(m, t) => format!("&{}{}", if *m { "mut " } else { "" }, show(t)),
            Written::Ptr(_, t) => format!("*{}", show(t)),
            Written::Slice(t) => format!("[{}]", show(t)),
            Written::Array(t) => format!("[{};]", show(t)),
            Written::Tuple(many) => format!("({})", list(many)),
            Written::Fn(params, ret) => format!("fn({})->{}", list(params), show(ret)),
            Written::Dyn(b) => format!("dyn {}", paths(b)),
            Written::Impl(b) => format!("impl {}", paths(b)),
        }
    }

    fn path_text(p: &Path) -> String {
        let mut out = String::new();
        if let Some(of) = &p.of {
            out += &format!("<{} as {}>", show(&of.0), of.1);
        }
        for s in &p.segs {
            out += &format!("::{}", s.name);
            let mut inside: Vec<_> = s.args.iter().map(show).collect();
            inside.extend(s.binds.iter().map(|(n, t)| format!("{n}={}", show(t))));
            if !inside.is_empty() {
                out += &format!("<{}>", inside.join(","));
            }
        }
        out
    }

    #[test]
    fn types_as_rust_writes_them() {
        for (text, expected) in [
            ("Vec<Vec<u8>>", "::Vec<::Vec<::u8>>"),
            ("&'a mut [T; N + 1]", "&mut [::T;]"),
            (
                "Box<dyn Fn(&str, u8) -> Option<u8> + Send + 'static>",
                "::Box<dyn ::Fn<(&::str,::u8),Output=::Option<::u8>>+::Send>",
            ),
            (
                "impl Iterator<Item = &'a str> + '_",
                "impl ::Iterator<Item=&::str>",
            ),
            ("<T as a::B<u8>>::C", "<::T as 2>::a::B<::u8>::C"),
            ("<[u8]>::len", "<[::u8] as 0>::len"),
            ("Vec::<u8>::new", "::Vec<::u8>::new"),
            ("unsafe extern \"C\" fn(x: u8, ...) -> !", "fn(::u8)->!"),
            ("for<'a> fn(&'a u8)", "fn(&::u8)->()"),
            ("(u8,)", "(::u8)"),
            ("(u8)", "::u8"),
            ("impl for<'a> Fn(&'a u8)", "impl ::Fn<(&::u8),Output=()>"),
            ("A<{ N }, 3, 'x', Item: B>", "::A<_,_,_,Item=impl ::B>"),
            ("$crate::a::T", "::crate::a::T"),
        ] {
            assert_eq!(show(&ty(text)), expected, "{text}");
        }
    }

    #[test]
    fn headers() {
        let h = Parser::new("#[a(b)] pub(crate) unsafe fn f<'a, T: A<u8> = B, const N: usize>(&'a mut self, (a, b): (u8, T), #[x] mut c: &[T]) -> R<T> where T::I: C, for<'b> &'b T: D {").header(&["fn"]);
        assert_eq!(h.generics.params.len(), 2);
        assert_eq!(h.generics.bounds.len(), 3);
        assert!(h.method);
        assert_eq!(
            h.params.iter().map(show).collect::<Vec<_>>(),
            ["&mut ::Self", "(::u8,::T)", "&[::T]"]
        );
        assert_eq!(show(&h.ret.unwrap()), "::R<::T>");
        let h = Parser::new("impl<T> A<T> for &B<T> where T: X {").header(&["impl"]);
        assert_eq!(
            (path_text(&h.of.unwrap()), show(&h.target.unwrap())),
            ("::A<::T>".into(), "&::B<::T>".into())
        );
        let h = Parser::new("type A<T>: B + C where T: D = E<T>;").header(&["type"]);
        assert_eq!(
            (h.bounds.len(), show(&h.value.unwrap())),
            (2, "::E<::T>".into())
        );
    }

    #[test]
    fn nothing_makes_it_loop_or_panic() {
        for text in [
            "", "<", "&", "dyn", "impl", "fn(", "A<", "A<B", "((((", "for", "é::<ü>", "'", "\"",
            "$", "[;", "where", "-",
        ] {
            ty(text);
            path(text);
            for w in ["fn", "impl", "type", "trait"] {
                Parser::new(&format!("{w} {text}")).header(&[w]);
                Parser::new(&format!("{w} x{text}")).header(&[w]);
                Parser::new(&format!("{w} x<{text}")).header(&[w]);
                Parser::new(&format!("{w} x({text}")).header(&[w]);
                Parser::new(&format!("{w} x where {text}")).header(&[w]);
            }
        }
        ty(&"(".repeat(5000));
        ty(&"A<".repeat(5000));
        ty(&"&".repeat(5000));
    }
}
