//! Types as people write them, in every language, read by one small parser.

#[derive(Clone, Debug, PartialEq)]
pub enum Written {
    Unknown,
    Null,
    /// A literal used as a type, quotes left out.
    Text(String),
    /// Dotted name and its arguments; arrays are named `[]`, maps `map`.
    Named(String, Vec<Written>),
    Or(Vec<Written>),
    Tuple(Vec<Written>),
    Function(Vec<Written>, Box<Written>),
    /// The first when the argument for the parameter passes the test, or else the second.
    Depends(String, When, Box<[Written; 2]>),
}

/// What a return type asks of an argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum When {
    Null,
    Text,
    List,
    /// The name of a class.
    Class,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Sign(&'static str),
    Text(String),
}

const SIGNS: &[&str] = &[
    "=>", "->", "...", "::", "||", "&&", "[", "]", "<", ">", "(", ")", "{", "}", ",", "|", "&",
    "*", "?", ".", ":", "=", ";", "\\", "!", "~", "+", "-",
];

/// Words that qualify a type without changing what it is.
const QUALIFIERS: &[&str] = &[
    "const",
    "mut",
    "dyn",
    "impl",
    "readonly",
    "volatile",
    "struct",
    "class",
    "enum",
    "union",
    "typename",
    "unsigned",
    "signed",
    "static",
    "final",
    "ref",
    "out",
    "in",
    "params",
    "register",
    "restrict",
    "unique",
    "infer",
    "keyof",
    "typeof",
    "async",
    "abstract",
    "scoped",
    "extern",
    "inline",
    "chan",
    "constexpr",
    "for",
    "asserts",
];

pub fn parse(text: &str) -> Written {
    let mut p = Parser {
        toks: tokens(text),
        at: 0,
        depth: 0,
    };
    let out = p.union();
    if p.at < p.toks.len() {
        // `unsigned long`, `T const`: trailing words are qualifiers too.
        while p.at < p.toks.len() {
            if !matches!(p.toks[p.at], Tok::Word(_) | Tok::Sign("*" | "&" | "&&")) {
                return Written::Unknown;
            }
            p.at += 1;
        }
    }
    out
}

fn tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            rest = &rest[c.len_utf8()..];
        } else if c == '\'' || c == '"' || c == '`' {
            // A quoted type (`"Foo"`), a literal type or a lifetime.
            let body = &rest[1..];
            match body.find(c) {
                Some(end) if c == '"' || !body[..end].contains([',', '>', ' ']) => {
                    let inner = &body[..end];
                    if inner
                        .chars()
                        .all(|c| c.is_alphanumeric() || "_.[], |".contains(c))
                        && inner.starts_with(|c: char| c.is_alphabetic() || c == '_')
                    {
                        out.extend(tokens(inner));
                    } else {
                        out.push(Tok::Text(inner.to_owned()));
                    }
                    rest = &body[end + 1..];
                }
                _ => {
                    let end = body
                        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .unwrap_or(body.len());
                    rest = &body[end..];
                }
            }
        } else if c.is_alphanumeric() || c == '_' || c == '$' || c == '@' {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$' || c == '@'))
                .unwrap_or(rest.len());
            out.push(Tok::Word(
                rest[..end].trim_start_matches(['$', '@']).to_owned(),
            ));
            rest = &rest[end..];
        } else if let Some(sign) = SIGNS.iter().find(|s| rest.starts_with(**s)) {
            out.push(Tok::Sign(sign));
            rest = &rest[sign.len()..];
        } else {
            out.push(Tok::Text(String::new()));
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn is(&self, sign: &str) -> bool {
        matches!(self.toks.get(self.at), Some(Tok::Sign(s)) if *s == sign)
    }

    fn word(&self) -> Option<&str> {
        match self.toks.get(self.at) {
            Some(Tok::Word(w)) => Some(w),
            _ => None,
        }
    }

    fn eat(&mut self, sign: &str) -> bool {
        let yes = self.is(sign);
        self.at += usize::from(yes);
        yes
    }

    fn union(&mut self) -> Written {
        self.depth += 1;
        if self.depth > 40 {
            self.at = self.toks.len();
            return Written::Unknown;
        }
        self.eat("|");
        let mut parts = vec![self.postfix()];
        loop {
            if self.eat("|") {
                parts.push(self.postfix());
            } else if self.is("&") && self.starts_type(self.at + 1) {
                // An intersection: its first member is a sound answer.
                self.at += 1;
                self.postfix();
            } else if self.is("+") {
                // `impl A + 'static`
                self.at += 1;
                if self.starts_type(self.at) {
                    self.postfix();
                }
            } else {
                break;
            }
        }
        self.depth -= 1;
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Written::Or(parts)
        }
    }

    fn starts_type(&self, at: usize) -> bool {
        matches!(
            self.toks.get(at),
            Some(Tok::Word(_) | Tok::Text(_) | Tok::Sign("(" | "[" | "{"))
        )
    }

    fn postfix(&mut self) -> Written {
        let mut out = self.primary();
        loop {
            if self.is("[") && matches!(self.toks.get(self.at + 1), Some(Tok::Sign("]" | ","))) {
                // `T[]`, `T[,]`
                while !self.eat("]") && self.at < self.toks.len() {
                    self.at += 1;
                }
                out = Written::Named("[]".into(), vec![out]);
            } else if self.is("[") {
                // `T["key"]`, `T[4]`
                self.skip("[", "]");
                out = Written::Unknown;
            } else if self.eat("?") {
                out = Written::Or(vec![out, Written::Null]);
            } else if self.eat("*") || self.eat("&&") || self.eat("!") {
            } else if self.is("&") && !self.starts_type(self.at + 1) {
                self.at += 1;
            } else {
                return out;
            }
        }
    }

    fn skip(&mut self, open: &str, close: &str) {
        let mut depth = 0;
        while self.at < self.toks.len() {
            if self.is(open) {
                depth += 1;
            } else if self.is(close) {
                depth -= 1;
                if depth == 0 {
                    self.at += 1;
                    return;
                }
            }
            self.at += 1;
        }
    }

    fn list(&mut self, close: &str) -> Vec<Written> {
        let mut out = Vec::new();
        while self.at < self.toks.len() && !self.eat(close) {
            if self.eat(",") || self.eat(";") || self.eat("...") {
                continue;
            }
            // `name: T`, `name?: T` of a function type.
            if matches!(self.toks.get(self.at), Some(Tok::Word(_))) {
                match (self.toks.get(self.at + 1), self.toks.get(self.at + 2)) {
                    (Some(Tok::Sign(":")), _) => self.at += 2,
                    (Some(Tok::Sign("?")), Some(Tok::Sign(":"))) => self.at += 3,
                    _ => {}
                }
            }
            let before = self.at;
            out.push(self.union());
            // `Item = T`, `T extends U`, default values: keep the first part.
            while self.at < self.toks.len() && !self.is(",") && !self.is(";") && !self.is(close) {
                if self.eat("=") {
                    let value = self.union();
                    *out.last_mut().expect("just pushed") = value;
                } else if self.is("(") || self.is("[") || self.is("<") {
                    let (open, shut) = match self.toks[self.at] {
                        Tok::Sign("(") => ("(", ")"),
                        Tok::Sign("[") => ("[", "]"),
                        _ => ("<", ">"),
                    };
                    self.skip(open, shut);
                } else {
                    self.at += 1;
                }
            }
            if self.at == before {
                self.at += 1;
            }
        }
        out
    }

    fn primary(&mut self) -> Written {
        while self.eat("*")
            || self.eat("&")
            || self.eat("&&")
            || self.eat("~")
            || self.eat("...")
            || self.eat("!")
            || self.eat("::")
            || self.eat("\\")
            || self.eat("-")
        {}
        if self.eat("?") {
            // PHP `?T`
            return Written::Or(vec![self.postfix(), Written::Null]);
        }
        if self.eat("(") {
            let inside = self.list(")");
            if self.eat("=>") || self.eat("->") {
                return Written::Function(inside, Box::new(self.union()));
            }
            return match inside.len() {
                1 => inside.into_iter().next().expect("one"),
                _ => Written::Tuple(inside),
            };
        }
        if self.eat("[") {
            // Go `[]T`, `[4]T`; Rust `[T; 4]`, `[T]`; TypeScript `[A, B]`.
            if self.eat("]") {
                return Written::Named("[]".into(), vec![self.postfix()]);
            }
            let number = matches!(self.word(), Some(w) if w.starts_with(|c: char| c.is_ascii_digit()))
                || self.is("...");
            if number {
                while !self.eat("]") && self.at < self.toks.len() {
                    self.at += 1;
                }
                return Written::Named("[]".into(), vec![self.postfix()]);
            }
            let start = self.at;
            let inside = self.list("]");
            let semicolon = self.toks[start..self.at.min(self.toks.len())]
                .iter()
                .any(|t| *t == Tok::Sign(";"));
            return match inside.len() {
                1 => Written::Named("[]".into(), inside),
                2 if semicolon => Written::Named("[]".into(), inside[..1].to_vec()),
                _ => Written::Tuple(inside),
            };
        }
        if self.is("{") {
            self.skip("{", "}");
            return Written::Unknown;
        }
        if let Some(Tok::Text(text)) = self.toks.get(self.at) {
            let text = text.clone();
            self.at += 1;
            return if text.is_empty() { Written::Unknown } else { Written::Text(text) };
        }
        let Some(first) = self.word().map(str::to_owned) else {
            self.at += 1;
            return Written::Unknown;
        };
        self.at += 1;
        if QUALIFIERS.contains(&first.as_str())
            && matches!(
                self.toks.get(self.at),
                Some(Tok::Word(_) | Tok::Sign("*" | "&" | "[" | "(" | "::"))
            )
        {
            return self.primary();
        }
        if matches!(first.as_str(), "func" | "fn" | "Fn" | "FnMut" | "FnOnce") && self.eat("(") {
            let inside = self.list(")");
            self.eat("->");
            let ret = if self.starts_type(self.at) || self.is("*") {
                self.union()
            } else {
                Written::Null
            };
            return Written::Function(inside, Box::new(ret));
        }
        if first == "map" && self.eat("[") {
            let key = self.union();
            self.eat("]");
            return Written::Named("map".into(), vec![key, self.postfix()]);
        }
        let mut name = first;
        let mut args = Vec::new();
        loop {
            if self.eat(".") || self.eat("::") || self.eat("\\") {
                if self.is("<") {
                    continue;
                }
                match self.word() {
                    Some(word) => {
                        let word = word.to_owned();
                        name.push('.');
                        name.push_str(&word);
                        self.at += 1;
                    }
                    None => return Written::Unknown,
                }
            } else if self.eat("<") {
                args = self.list(">");
            } else if self.is("[")
                && (name.ends_with("Literal")
                    || !matches!(
                        self.toks.get(self.at + 1),
                        Some(Tok::Sign("]" | ",") | Tok::Text(_))
                    ))
            {
                self.at += 1;
                args = self.list("]");
            } else {
                break;
            }
        }
        if matches!(
            name.as_str(),
            "None" | "null" | "undefined" | "nil" | "void" | "never" | "NoReturn" | "Never"
        ) {
            return Written::Null;
        }
        Written::Named(name, args)
    }
}

#[cfg(test)]
mod tests {
    use super::{Written::*, *};

    fn n(name: &str, args: Vec<Written>) -> Written {
        Named(name.into(), args)
    }

    #[test]
    fn types_of_ten_languages() {
        let string = || n("string", vec![]);
        for (text, expected) in [
            (
                "dict[str, Foo]",
                n("dict", vec![n("str", vec![]), n("Foo", vec![])]),
            ),
            ("\"Foo\" | None", Or(vec![n("Foo", vec![]), Null])),
            ("Optional[a.B]", n("Optional", vec![n("a.B", vec![])])),
            ("string[]", n("[]", vec![string()])),
            (
                "Map<string, T[]>",
                n("Map", vec![string(), n("[]", vec![n("T", vec![])])]),
            ),
            (
                "(a: T, b?: U) => string",
                Function(vec![n("T", vec![]), n("U", vec![])], Box::new(string())),
            ),
            (
                "map[string][]*pkg.T",
                n("map", vec![string(), n("[]", vec![n("pkg.T", vec![])])]),
            ),
            ("[]string", n("[]", vec![string()])),
            ("*T", n("T", vec![])),
            ("&'a mut Vec<u8>", n("Vec", vec![n("u8", vec![])])),
            (
                "std::collections::HashMap<K, V>",
                n(
                    "std.collections.HashMap",
                    vec![n("K", vec![]), n("V", vec![])],
                ),
            ),
            (
                "Box<dyn Fn(&str) -> u8 + Send>",
                n(
                    "Box",
                    vec![Function(vec![n("str", vec![])], Box::new(n("u8", vec![])))],
                ),
            ),
            ("[u8; 4]", n("[]", vec![n("u8", vec![])])),
            ("const std::string&", n("std.string", vec![])),
            (
                "std::vector<int> const &",
                n("std.vector", vec![n("int", vec![])]),
            ),
            ("List<string>?", Or(vec![n("List", vec![string()]), Null])),
            ("?\\App\\User", Or(vec![n("App.User", vec![]), Null])),
            ("(int, string)", Tuple(vec![n("int", vec![]), string()])),
            (
                "impl Iterator<Item = u8>",
                n("Iterator", vec![n("u8", vec![])]),
            ),
        ] {
            assert_eq!(parse(text), expected, "{text}");
        }
    }

    #[test]
    fn nothing_makes_it_loop_or_panic() {
        for text in [
            "", "<", "[", "((((", "a<b<c", "'", "\"", "|", "a[", "=>", "é<ü>", "{a:b}[", "map[",
        ] {
            parse(text);
        }
        parse(&"(".repeat(5000));
        parse(&"A<".repeat(5000));
    }
}
