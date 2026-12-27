//! Types as TypeScript and JSDoc write them.

#[derive(Clone, Debug, PartialEq)]
pub enum Ts {
    Unknown,
    Name(String, Vec<Ts>),
    /// `"a"`
    Text(String),
    Number,
    Template,
    Array(Box<Ts>),
    Tuple(Vec<Ts>),
    Rest(Box<Ts>),
    Or(Vec<Ts>),
    And(Vec<Ts>),
    Function(Vec<Var>, Vec<Ts>, Box<Ts>),
    /// `new (…) => T`
    Builds(Vec<Var>, Vec<Ts>, Box<Ts>),
    /// `{ … }`, at this offset.
    Object(usize),
    Mapped(String, Box<Ts>, Box<Ts>),
    Keyof(Box<Ts>),
    TypeOf(String),
    At(Box<Ts>, Box<Ts>),
    /// `A extends B ? C : D`
    Cond(Box<[Ts; 4]>),
    /// `x is T`
    Is(Box<Ts>),
    Infer(String),
    /// `import("m").a.b<T>`
    Import(String, String, Vec<Ts>),
}

/// `T extends A = B`
#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    pub name: String,
    pub bound: Option<Ts>,
    pub default: Option<Ts>,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Sign(&'static str),
    Text(String),
    Number,
    Template,
}

const SIGNS: &[&str] = &[
    "=>", "...", "[", "]", "<", ">", "(", ")", "{", "}", ",", "|", "&", "*", "?", ".", ":", "=", ";", "!", "+",
    "-", "#", "@", "/",
];

const MAX_DEPTH: usize = 60;

pub fn parse(text: &str) -> Ts {
    let mut p = Parser::new(text);
    let out = p.ty();
    if p.at < p.toks.len() {
        return Ts::Unknown;
    }
    out
}

/// One declared parameter: `const T extends A = B`.
pub fn parameter(text: &str) -> Option<Var> {
    Parser::new(text).var()
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    at: usize,
    depth: usize,
}

fn tokens(text: &str) -> Vec<(Tok, usize)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let start = i;
        if c.is_whitespace() {
            i += c.len_utf8();
        } else if text[i..].starts_with("//") {
            i += text[i..].find('\n').unwrap_or(text.len() - i);
        } else if text[i..].starts_with("/*") {
            i += text[i..].find("*/").map_or(text.len() - i, |e| e + 2);
        } else if matches!(c, '"' | '\'' | '`') {
            i += 1;
            while i < bytes.len() && bytes[i] != c as u8 {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i = i.min(bytes.len());
            let inner = text.get(start + 1..i).unwrap_or("").to_owned();
            i = (i + 1).min(bytes.len());
            while !text.is_char_boundary(i) {
                i += 1;
            }
            let hole = c == '`' && inner.contains("${");
            out.push((if hole { Tok::Template } else { Tok::Text(inner) }, start));
        } else if c.is_ascii_digit() {
            i += text[i..]
                .find(|c: char| !(c.is_alphanumeric() || c == '.' || c == '_'))
                .unwrap_or(text.len() - i);
            out.push((Tok::Number, start));
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            i += text[i..]
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(text.len() - i);
            out.push((Tok::Word(text[start..i].to_owned()), start));
        } else if let Some(sign) = SIGNS.iter().find(|s| text[i..].starts_with(**s)) {
            out.push((Tok::Sign(sign), start));
            i += sign.len();
        } else {
            i += c.len_utf8();
        }
    }
    out
}

impl Parser {
    fn new(text: &str) -> Self {
        Self {
            toks: tokens(text),
            at: 0,
            depth: 0,
        }
    }

    fn peek(&self, ahead: usize) -> Option<&Tok> {
        self.toks.get(self.at + ahead).map(|t| &t.0)
    }

    fn is(&self, sign: &str) -> bool {
        self.sign(0, sign)
    }

    fn sign(&self, ahead: usize, sign: &str) -> bool {
        matches!(self.peek(ahead), Some(Tok::Sign(s)) if *s == sign)
    }

    fn eat(&mut self, sign: &str) -> bool {
        let yes = self.is(sign);
        self.at += usize::from(yes);
        yes
    }

    fn word(&self, ahead: usize) -> &str {
        match self.peek(ahead) {
            Some(Tok::Word(w)) => w,
            _ => "",
        }
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let yes = self.word(0) == word;
        self.at += usize::from(yes);
        yes
    }

    fn end(&mut self) -> Ts {
        self.at = self.toks.len();
        Ts::Unknown
    }

    /// Past the bracket that closes the one at `from`.
    fn after(&self, from: usize) -> usize {
        let mut depth = 0i32;
        for (i, (tok, _)) in self.toks.iter().enumerate().skip(from) {
            match tok {
                Tok::Sign("(" | "[" | "{" | "<") => depth += 1,
                Tok::Sign(")" | "]" | "}" | ">") => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
        }
        self.toks.len()
    }

    fn ty(&mut self) -> Ts {
        self.depth += 1;
        let out = if self.depth > MAX_DEPTH {
            self.end()
        } else {
            self.whole()
        };
        self.depth -= 1;
        out
    }

    fn whole(&mut self) -> Ts {
        // `asserts x is T`, `x is T`
        if self.word(0) == "asserts" && !self.word(1).is_empty() && self.word(1) != "is" {
            self.at += 2;
            return if self.eat_word("is") {
                self.ty();
                Ts::Name("void".into(), vec![])
            } else {
                Ts::Name("void".into(), vec![])
            };
        }
        if self.word(1) == "is" && !self.word(0).is_empty() {
            self.at += 2;
            return Ts::Is(Box::new(self.ty()));
        }
        if let Some(function) = self.function() {
            return function;
        }
        let first = self.union();
        if self.word(0) == "extends" {
            self.at += 1;
            let bound = match self.function() {
                Some(function) => function,
                None => self.union(),
            };
            if !self.eat("?") {
                // The end of a constraint inside `infer U extends X ? …` or a bound.
                return first;
            }
            let yes = self.ty();
            self.eat(":");
            let no = self.ty();
            return Ts::Cond(Box::new([first, bound, yes, no]));
        }
        first
    }

    fn function(&mut self) -> Option<Ts> {
        let start = self.at;
        let builds = self.word(0) == "new" || self.word(0) == "abstract" && self.word(1) == "new";
        if builds {
            self.at += if self.word(0) == "new" { 1 } else { 2 };
        }
        let mut vars = Vec::new();
        let generic = self.is("<");
        if generic {
            vars = self.vars();
        }
        if self.is("(") {
            let shut = self.after(self.at);
            if matches!(self.toks.get(shut), Some((Tok::Sign("=>"), _))) {
                self.at += 1;
                let params = self.params();
                self.at = shut + 1;
                let ret = Box::new(self.ty());
                return Some(if builds {
                    Ts::Builds(vars, params, ret)
                } else {
                    Ts::Function(vars, params, ret)
                });
            }
        }
        // JSDoc: `function(string, number): boolean`
        if self.word(0) == "function" && self.sign(1, "(") {
            self.at += 2;
            let params = self.params();
            let ret = if self.eat(":") { self.ty() } else { Ts::Unknown };
            return Some(Ts::Function(vars, params, Box::new(ret)));
        }
        self.at = start;
        None
    }

    fn vars(&mut self) -> Vec<Var> {
        let mut out = Vec::new();
        self.eat("<");
        while self.at < self.toks.len() && !self.eat(">") {
            let before = self.at;
            out.extend(self.var());
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
        out
    }

    fn var(&mut self) -> Option<Var> {
        while matches!(self.word(0), "const" | "in" | "out") && !self.word(1).is_empty() && self.word(1) != "extends" {
            self.at += 1;
        }
        let name = self.word(0).to_owned();
        if name.is_empty() {
            return None;
        }
        self.at += 1;
        let bound = self.eat_word("extends").then(|| self.ty());
        let default = self.eat("=").then(|| self.ty());
        Some(Var { name, bound, default })
    }

    /// After `(`, up to and past `)`.
    fn params(&mut self) -> Vec<Ts> {
        let mut out = Vec::new();
        while self.at < self.toks.len() && !self.eat(")") {
            let before = self.at;
            let rest = self.eat("...");
            let mut this = false;
            // A pattern or a name, then `:` or `?:`.
            let after = if self.is("{") || self.is("[") {
                self.after(self.at)
            } else {
                this = self.word(0) == "this";
                self.at + 1
            };
            let sign = |i: usize, s: &str| matches!(self.toks.get(i), Some((Tok::Sign(t), _)) if *t == s);
            if sign(after, ":") {
                self.at = after + 1;
            } else if sign(after, "?") && sign(after + 1, ":") {
                self.at = after + 2;
            }
            // Without a name it is a type of JSDoc's `function(A, B)`.
            let ty = self.ty();
            if !this {
                out.push(if rest { Ts::Rest(Box::new(ty)) } else { ty });
            }
            while self.at < self.toks.len() && !self.is(",") && !self.is(")") {
                self.at += 1;
            }
            self.eat(",");
            if self.at == before {
                self.at += 1;
            }
        }
        out
    }

    fn union(&mut self) -> Ts {
        self.eat("|");
        let mut parts = vec![self.inter()];
        while self.eat("|") {
            parts.push(self.inter());
        }
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Ts::Or(parts)
        }
    }

    fn inter(&mut self) -> Ts {
        self.eat("&");
        let mut parts = vec![self.unary()];
        while self.eat("&") {
            parts.push(self.unary());
        }
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Ts::And(parts)
        }
    }

    fn unary(&mut self) -> Ts {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.end();
        }
        let next = !matches!(self.peek(1), None | Some(Tok::Sign("," | ")" | ">" | "|" | "&" | "[" | "." | "=" | ";" | "}")));
        let out = match self.word(0) {
            "keyof" if next => {
                self.at += 1;
                Ts::Keyof(Box::new(self.unary()))
            }
            "readonly" | "unique" if next || self.sign(1, "[") => {
                self.at += 1;
                self.unary()
            }
            "infer" if next || !self.word(1).is_empty() => {
                let name = self.word(1).to_owned();
                self.at += 2;
                // `infer U extends X`, unless it is the condition itself.
                if self.word(0) == "extends" {
                    let start = self.at;
                    self.at += 1;
                    self.union();
                    if self.is("?") {
                        self.at = start;
                    }
                }
                Ts::Infer(name)
            }
            "typeof" if next => {
                self.at += 1;
                self.type_of()
            }
            _ => self.postfix(),
        };
        self.depth -= 1;
        out
    }

    fn type_of(&mut self) -> Ts {
        let mut name = String::new();
        if self.word(0) == "import" && self.sign(1, "(") {
            return self.postfix();
        }
        while let Some(Tok::Word(word)) = self.peek(0) {
            name.push_str(word);
            self.at += 1;
            if self.is(".") && !self.word(1).is_empty() {
                name.push('.');
                self.at += 1;
            } else {
                break;
            }
        }
        if self.is("<") {
            self.at = self.after(self.at);
        }
        let out = Ts::TypeOf(name);
        self.brackets(out)
    }

    fn postfix(&mut self) -> Ts {
        // JSDoc: `?T`, `!T`, `...T`
        if self.eat("?") {
            return if self.at < self.toks.len() && !self.is(")") && !self.is(">") && !self.is(",") {
                self.unary()
            } else {
                Ts::Unknown
            };
        }
        if self.eat("...") {
            return Ts::Rest(Box::new(self.unary()));
        }
        self.eat("!");
        let first = self.primary();
        self.brackets(first)
    }

    fn brackets(&mut self, mut out: Ts) -> Ts {
        loop {
            if self.is("[") && self.sign(1, "]") {
                self.at += 2;
                out = Ts::Array(Box::new(out));
            } else if self.is("[") {
                self.at += 1;
                let key = self.ty();
                self.eat("]");
                out = Ts::At(Box::new(out), Box::new(key));
            } else if self.is("!") || self.is("=") && self.at + 1 == self.toks.len() {
                // JSDoc: `T!`, `T=`
                self.at += 1;
            } else if self.is("?") && matches!(self.peek(1), None | Some(Tok::Sign("," | "]" | ")"))) {
                // `[A, B?]`
                self.at += 1;
            } else {
                return out;
            }
        }
    }

    fn list(&mut self, close: &str) -> Vec<Ts> {
        let mut out = Vec::new();
        while self.at < self.toks.len() && !self.eat(close) {
            let before = self.at;
            let rest = self.eat("...");
            // `[name: T, name?: U]`
            if close == "]" && !self.word(0).is_empty() {
                if self.sign(1, ":") {
                    self.at += 2;
                } else if self.sign(1, "?") && self.sign(2, ":") {
                    self.at += 3;
                }
            }
            let ty = self.ty();
            out.push(if rest { Ts::Rest(Box::new(ty)) } else { ty });
            self.eat("?");
            if !self.eat(",") && !self.is(close) {
                self.at = self.at.max(before + 1);
                while self.at < self.toks.len() && !self.is(",") && !self.is(close) {
                    self.at += 1;
                }
                self.eat(",");
            }
        }
        out
    }

    fn primary(&mut self) -> Ts {
        let Some((tok, offset)) = self.toks.get(self.at).cloned() else {
            return Ts::Unknown;
        };
        match tok {
            Tok::Text(text) => {
                self.at += 1;
                Ts::Text(text)
            }
            Tok::Template => {
                self.at += 1;
                Ts::Template
            }
            Tok::Number => {
                self.at += 1;
                Ts::Number
            }
            Tok::Sign("-") => {
                self.at += 2;
                Ts::Number
            }
            Tok::Sign("(") => {
                self.at += 1;
                let out = self.ty();
                while self.at < self.toks.len() && !self.eat(")") {
                    self.at += 1;
                }
                out
            }
            Tok::Sign("[") => {
                self.at += 1;
                Ts::Tuple(self.list("]"))
            }
            Tok::Sign("{") => self.object(offset),
            Tok::Word(word) => {
                self.at += 1;
                if word == "import" && self.eat("(") {
                    let Some(Tok::Text(module)) = self.peek(0).cloned() else {
                        return Ts::Unknown;
                    };
                    while self.at < self.toks.len() && !self.eat(")") {
                        self.at += 1;
                    }
                    let mut name = String::new();
                    while self.is(".") && !self.word(1).is_empty() {
                        if !name.is_empty() {
                            name.push('.');
                        }
                        name.push_str(self.word(1));
                        self.at += 2;
                    }
                    let args = if self.eat("<") { self.list(">") } else { vec![] };
                    return Ts::Import(module, name, args);
                }
                let mut name = word;
                loop {
                    if self.is(".") && !self.word(1).is_empty() {
                        name.push('.');
                        name.push_str(self.word(1));
                        self.at += 2;
                    } else if self.is(".") && self.sign(1, "<") {
                        // JSDoc: `Array.<T>`
                        self.at += 1;
                    } else {
                        break;
                    }
                }
                let args = if self.eat("<") { self.list(">") } else { vec![] };
                Ts::Name(name, args)
            }
            Tok::Sign(_) => {
                self.at += 1;
                Ts::Unknown
            }
        }
    }

    fn object(&mut self, offset: usize) -> Ts {
        let shut = self.after(self.at);
        // `{ readonly [K in Keys as X]?: T }`
        let mut i = 1;
        while matches!(self.peek(i), Some(Tok::Sign("+" | "-"))) || self.word(i) == "readonly" {
            i += 1;
        }
        if self.sign(i, "[") && !self.word(i + 1).is_empty() && self.word(i + 2) == "in" {
            let name = self.word(i + 1).to_owned();
            self.at += i + 3;
            let keys = self.ty();
            if self.eat_word("as") {
                self.ty();
            }
            self.eat("]");
            while matches!(self.peek(0), Some(Tok::Sign("+" | "-" | "?"))) {
                self.at += 1;
            }
            let body = if self.eat(":") { self.ty() } else { Ts::Unknown };
            self.at = shut;
            return Ts::Mapped(name, Box::new(keys), Box::new(body));
        }
        self.at = shut;
        Ts::Object(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::{Ts::*, *};

    fn n(name: &str, args: Vec<Ts>) -> Ts {
        Name(name.into(), args)
    }

    fn b(t: Ts) -> Box<Ts> {
        Box::new(t)
    }

    #[test]
    fn what_people_write() {
        let s = || n("string", vec![]);
        for (text, expected) in [
            ("string[]", Array(b(s()))),
            ("readonly a.B<string>[]", Array(b(n("a.B", vec![s()])))),
            ("(a: string, ...b: string[]) => void", Function(vec![], vec![s(), Rest(b(Array(b(s()))))], b(n("void", vec![])))),
            ("((a) => string) | null", Or(vec![Function(vec![], vec![n("a", vec![])], b(s())), n("null", vec![])])),
            ("{ [K in keyof T]?: T[K] }", Mapped("K".into(), b(Keyof(b(n("T", vec![])))), b(At(b(n("T", vec![])), b(n("K", vec![])))))),
            ("T extends (infer U)[] ? U : never", Cond(Box::new([n("T", vec![]), Array(b(Infer("U".into()))), n("U", vec![]), n("never", vec![])]))),
            ("x is Foo", Is(b(n("Foo", vec![])))),
            ("[a: string, b?: string]", Tuple(vec![s(), s()])),
            ("Array.<string>", n("Array", vec![s()])),
            ("import('./x').A.B", Import("./x".into(), "A.B".into(), vec![])),
            ("typeof a.b", TypeOf("a.b".into())),
            ("| 'a' | \"b\"", Or(vec![Text("a".into()), Text("b".into())])),
            ("A & { b: string }", And(vec![n("A", vec![]), Object(4)])),
        ] {
            assert_eq!(parse(text), expected, "{text}");
        }
    }

    #[test]
    fn nothing_makes_it_loop_or_panic() {
        for text in ["", "<", "[", "((((", "a<b<c", "'", "é`", "|", "a[", "=>", "{[K in", "new", "(...", "a.b.", "\\'é"] {
            parse(text);
        }
        parse(&"(".repeat(5000));
        parse(&"A<".repeat(5000));
        parse(&"keyof ".repeat(5000));
    }
}
