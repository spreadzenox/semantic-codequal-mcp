//! `macro_rules!` of the project, followed where they declare something:
//! `impl_stream!(Args, Arg);` gives `Args` its methods.
//!
//! Only declarations are read from what a macro writes. Each token keeps its
//! place in the macro, which leads back to the `fn` that was written there.
use super::hir::*;
use super::types::{self, Parser, Tok};
use crate::unit::Name;
use std::collections::HashMap;
use std::rc::Rc;

/// What a call of a macro may write, and how deep macros may call each other.
pub const LONG: usize = 200_000;
pub const DEEP: u32 = 24;

#[derive(Clone, Debug)]
pub struct Token {
    text: Rc<str>,
    /// Place in the file of the macro; `NO` for what the call gave.
    at: u32,
}

/// `a, $x, $(…),*`: one side of a rule.
enum Part {
    Token(Token),
    /// Name and fragment, empty on the right side.
    Var(Rc<str>, Rc<str>),
    Many(Vec<Part>, Option<Rc<str>>, char),
}

#[derive(Clone)]
enum Bound {
    One(Vec<Token>),
    Many(Rc<Vec<Binds>>),
}

type Binds = HashMap<Rc<str>, Bound>;

/// What the text written by a macro declares.
#[derive(Default)]
pub struct Made {
    pub items: Vec<Item>,
    pub uses: Vec<Use>,
    /// Macros it calls in turn.
    pub calls: Vec<(Path, Vec<Token>)>,
}

/// Same for the inside of an `impl`.
#[derive(Default)]
pub struct Members {
    pub types: Vec<Assoc>,
    pub consts: Vec<(Name, Written, u32)>,
    pub fns: Vec<Func>,
    pub calls: Vec<(Path, Vec<Token>)>,
}

pub fn lex(text: &str, base: u32) -> Vec<Token> {
    let place = |s: usize| if base == NO { NO } else { base + s as u32 };
    let spans = types::spans(text);
    let token = |(_, from, to): &(Tok<'_>, usize, usize)| Token {
        text: text[*from..*to].into(),
        at: place(*from),
    };
    spans.iter().map(token).collect()
}

fn opens(t: &str) -> bool {
    matches!(t, "(" | "[" | "{")
}

fn closes(t: &str) -> bool {
    matches!(t, ")" | "]" | "}")
}

fn is_word(t: &str) -> bool {
    t.starts_with(|c: char| c == '_' || c.is_alphabetic()) && !t.contains(['"', '\''])
}

/// Past the group that opens at `i`, or past one token.
fn past(toks: &[Token], i: usize) -> usize {
    let mut depth = 0;
    for (j, t) in toks.iter().enumerate().skip(i) {
        if opens(&t.text) {
            depth += 1;
        } else if closes(&t.text) {
            depth -= 1;
        }
        if depth <= 0 {
            return j + 1;
        }
    }
    toks.len()
}

fn parts(toks: &[Token]) -> Vec<Part> {
    let mut out = Vec::new();
    let mut i = 0;
    let text = |i: usize| toks.get(i).map_or("", |t| &*t.text);
    while i < toks.len() {
        if text(i) != "$" {
            out.push(Part::Token(toks[i].clone()));
            i += 1;
            continue;
        }
        if text(i + 1) == "(" {
            let end = past(toks, i + 1);
            let inner = parts(&toks[i + 2..end - 1]);
            let is_op = |t: &str| matches!(t, "*" | "+" | "?");
            i = end;
            let mut sep = None;
            if !is_op(text(i)) || is_op(text(i + 1)) && text(i) != "*" {
                sep = toks.get(i).map(|t| t.text.clone());
                i += 1;
            }
            let op = text(i).chars().next().unwrap_or('*');
            i += 1;
            out.push(Part::Many(inner, sep, op));
        } else if text(i + 1) == "crate" {
            out.push(Part::Token(Token {
                text: "$crate".into(),
                at: toks[i].at,
            }));
            i += 2;
        } else if is_word(text(i + 1)) && text(i + 2) == ":" && is_word(text(i + 3)) {
            out.push(Part::Var(
                toks[i + 1].text.clone(),
                toks[i + 3].text.clone(),
            ));
            i += 4;
        } else {
            let name = toks.get(i + 1).map_or("".into(), |t| t.text.clone());
            out.push(Part::Var(name, "".into()));
            i += 2;
        }
    }
    out
}

/// The end of what `kind` takes from `i` on.
fn fragment(kind: &str, toks: &[Token], i: usize) -> Option<usize> {
    let first = &*toks.get(i)?.text;
    let stops: &[&str] = match kind {
        "ident" => return (is_word(first) && first != "_").then_some(i + 1),
        "lifetime" => return first.starts_with('\'').then_some(i + 1),
        "tt" => return (!closes(first)).then(|| past(toks, i)),
        "block" => return (first == "{").then(|| past(toks, i)),
        "vis" => {
            if first != "pub" {
                return Some(i);
            }
            let next = |j: usize| toks.get(j).map_or("", |t| &*t.text);
            let within =
                next(i + 1) == "(" && matches!(next(i + 2), "crate" | "self" | "super" | "in");
            return Some(if within { past(toks, i + 1) } else { i + 1 });
        }
        "literal" => {
            let j = i + usize::from(first == "-");
            let t = &*toks.get(j)?.text;
            let is = matches!(t, "true" | "false")
                || !is_word(t)
                    && t.starts_with(|c: char| c.is_alphanumeric() || c == '"' || c == '\'');
            return is.then_some(j + 1);
        }
        "item" => {
            let mut j = i;
            while let Some(t) = toks.get(j) {
                let brace = &*t.text == "{";
                j = past(toks, j);
                if brace || &*t.text == ";" {
                    break;
                }
            }
            return Some(j);
        }
        "ty" | "path" => &[",", ";", "=>", "=", "|", "{", ":", ">", "as", "where"],
        "pat" | "pat_param" => &["=>", ",", "=", "if", "in"],
        "meta" => &[","],
        _ => &[",", ";", "=>"],
    };
    let typed = matches!(kind, "ty" | "path");
    let (mut j, mut angles) = (i, 0);
    while let Some(t) = toks.get(j) {
        let t = &*t.text;
        if closes(t) || angles == 0 && stops.contains(&t) {
            break;
        }
        if typed && t == "<" {
            angles += 1;
        } else if typed && t == ">" {
            angles -= 1;
        }
        j = past(toks, j);
    }
    (j > i).then_some(j)
}

fn fits(parts: &[Part], toks: &[Token], mut i: usize, b: &mut Binds) -> Option<usize> {
    for p in parts {
        match p {
            Part::Token(t) => {
                if toks.get(i)?.text != t.text {
                    return None;
                }
                i += 1;
            }
            Part::Var(name, kind) => {
                let end = fragment(kind, toks, i)?;
                b.insert(name.clone(), Bound::One(toks[i..end].to_vec()));
                i = end;
            }
            Part::Many(inner, sep, op) => {
                let mut many = Vec::new();
                loop {
                    let mut from = i;
                    if let (false, Some(s)) = (many.is_empty(), sep) {
                        if toks.get(from).is_none_or(|t| t.text != *s) {
                            break;
                        }
                        from += 1;
                    }
                    let mut here = Binds::new();
                    match fits(inner, toks, from, &mut here) {
                        Some(end) if end > i => {
                            many.push(here);
                            i = end;
                        }
                        _ => break,
                    }
                    if *op == '?' {
                        break;
                    }
                }
                if *op == '+' && many.is_empty() {
                    return None;
                }
                let many = Rc::new(many);
                let mut names = Vec::new();
                variables(inner, &mut names);
                for n in names {
                    b.insert(n, Bound::Many(many.clone()));
                }
            }
        }
    }
    Some(i)
}

fn variables(parts: &[Part], out: &mut Vec<Rc<str>>) {
    for p in parts {
        match p {
            Part::Token(_) => {}
            Part::Var(name, _) => out.push(name.clone()),
            Part::Many(inner, ..) => variables(inner, out),
        }
    }
}

fn write(parts: &[Part], b: &Binds, out: &mut Vec<Token>) {
    for p in parts {
        if out.len() > LONG {
            return;
        }
        match p {
            Part::Token(t) => out.push(t.clone()),
            Part::Var(name, _) => {
                if let Some(Bound::One(toks)) = b.get(name) {
                    out.extend(toks.iter().cloned());
                }
            }
            Part::Many(inner, sep, _) => {
                let mut names = Vec::new();
                variables(inner, &mut names);
                let lengths = names.iter().filter_map(|n| match b.get(n) {
                    Some(Bound::Many(l)) => Some(l.len()),
                    _ => None,
                });
                let count = lengths.max().unwrap_or(0);
                for k in 0..count {
                    let mut here = b.clone();
                    for n in &names {
                        if let Some(Bound::Many(l)) = b.get(n) {
                            if let Some(x) = l.get(k).and_then(|l| l.get(n)) {
                                here.insert(n.clone(), x.clone());
                            }
                        }
                    }
                    if let (true, Some(s)) = (k > 0, sep) {
                        out.push(Token {
                            text: s.clone(),
                            at: NO,
                        });
                    }
                    write(inner, &here, out);
                }
            }
        }
    }
}

/// What `rules` write for `given`, the tokens inside the brackets of a call.
pub fn expand(rules: &Rules, given: &[Token]) -> Option<Vec<Token>> {
    let toks = lex(&rules.text, rules.at);
    let open = toks.iter().position(|t| opens(&t.text))?;
    let end = past(&toks, open) - 1;
    let mut i = open + 1;
    while i < end {
        let left = i;
        i = past(&toks, left);
        if toks.get(i).is_none_or(|t| &*t.text != "=>") {
            return None;
        }
        let right = i + 1;
        i = past(&toks, right);
        let inside = |from: usize, to: usize| toks.get(from + 1..to - 1);
        let pattern = parts(inside(left, right - 1)?);
        let mut binds = Binds::new();
        if fits(&pattern, given, 0, &mut binds) == Some(given.len()) {
            let mut out = Vec::new();
            write(&parts(inside(right, i)?), &binds, &mut out);
            return Some(out);
        }
        i += usize::from(toks.get(i).is_some_and(|t| &*t.text == ";"));
    }
    None
}

/// `paste!`: `[<get_ $name:snake>]` is one word.
pub fn paste(toks: &[Token]) -> Vec<Token> {
    let mut out = Vec::with_capacity(toks.len());
    let text = |i: usize| toks.get(i).map_or("", |t| &*t.text);
    let mut i = 0;
    while i < toks.len() {
        let end = past(toks, i);
        if text(i) != "[" || text(i + 1) != "<" || text(end - 2) != ">" {
            out.push(toks[i].clone());
            i += 1;
            continue;
        }
        let mut words: Vec<String> = Vec::new();
        let mut j = i + 2;
        while j < end - 2 {
            if text(j) == ":" {
                if let Some(last) = words.last_mut() {
                    *last = cased(last, text(j + 1));
                }
                j += 2;
            } else {
                words.push(text(j).trim_matches('"').to_owned());
                j += 1;
            }
        }
        out.push(Token {
            text: words.concat().into(),
            at: toks[i].at,
        });
        i = end;
    }
    out
}

fn cased(word: &str, how: &str) -> String {
    match how {
        "lower" => word.to_lowercase(),
        "upper" => word.to_uppercase(),
        "snake" => {
            let mut out = String::new();
            for (i, c) in word.char_indices() {
                if c.is_uppercase() && i > 0 && !out.ends_with('_') {
                    out.push('_');
                }
                out.extend(c.to_lowercase());
            }
            out
        }
        "camel" => word
            .split('_')
            .map(|p| {
                let mut c = p.chars();
                let first = c.next().map(|c| c.to_uppercase().to_string());
                let rest = c.as_str();
                let rest = if rest.contains(char::is_lowercase) {
                    rest.to_owned()
                } else {
                    rest.to_lowercase()
                };
                first.unwrap_or_default() + &rest
            })
            .collect(),
        _ => word.to_owned(),
    }
}

/// Reads the declarations among `toks`.
struct Reading<'a> {
    toks: &'a [Token],
    i: usize,
    rules: &'a Rules,
}

fn text_of(toks: &[Token]) -> String {
    let mut out = String::new();
    for t in toks {
        out.push_str(&t.text);
        out.push(' ');
    }
    out
}

/// What was written before a declaration.
#[derive(Default)]
struct Before {
    derives: Vec<Path>,
    dead: bool,
    is_async: bool,
}

/// `[(a, b), …]` split at `,` outside brackets.
fn split(toks: &[Token]) -> Vec<&[Token]> {
    let (mut out, mut from, mut i, mut angles) = (Vec::new(), 0, 0, 0);
    while i < toks.len() {
        match &*toks[i].text {
            "<" => angles += 1,
            ">" => angles -= 1,
            "," if angles == 0 => {
                out.push(&toks[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        i = past(toks, i);
    }
    if from < toks.len() {
        out.push(&toks[from..]);
    }
    out
}

impl<'a> Reading<'a> {
    fn text(&self, ahead: usize) -> &'a str {
        self.toks.get(self.i + ahead).map_or("", |t| &t.text)
    }

    /// Attributes, `pub`, `unsafe`, … before a declaration.
    fn before(&mut self) -> Before {
        let mut out = Before::default();
        loop {
            match self.text(0) {
                "#" => {
                    self.i += 1 + usize::from(self.text(1) == "!");
                    let end = past(self.toks, self.i);
                    let inside = self.toks.get(self.i + 1..end - 1).unwrap_or(&[]);
                    let all = inside.get(2..inside.len().max(3) - 1).unwrap_or(&[]);
                    match inside.first().map(|t| &*t.text) {
                        Some("derive") => {
                            out.derives
                                .extend(split(all).into_iter().map(|p| types::path(&text_of(p))));
                        }
                        Some("cfg") => out.dead |= !super::read::live(&text_of(all)),
                        _ => {}
                    }
                    self.i = end;
                }
                "pub" => {
                    self.i += 1;
                    if self.text(0) == "(" {
                        self.i = past(self.toks, self.i);
                    }
                }
                "async" => {
                    out.is_async = true;
                    self.i += 1;
                }
                "unsafe" | "default" | "extern" => self.i += 1,
                "const" if matches!(self.text(1), "fn" | "unsafe" | "async" | "extern") => {
                    self.i += 1
                }
                t if t.starts_with('"') => self.i += 1,
                _ => return out,
            }
        }
    }

    /// From here to `{` or `;`, and what the braces hold.
    fn head(&mut self) -> (&'a [Token], &'a [Token]) {
        let from = self.i;
        let mut upto = from;
        while upto < self.toks.len() && !matches!(&*self.toks[upto].text, "{" | ";") {
            upto = past(self.toks, upto);
        }
        self.i = past(self.toks, upto).min(self.toks.len());
        let body = match self.toks.get(upto) {
            Some(t) if &*t.text == "{" => &self.toks[upto + 1..(self.i - 1).max(upto + 1)],
            _ => &[],
        };
        (&self.toks[from..upto], body)
    }

    fn decl(&self, at: u32, among: &[(u32, u32, u32)]) -> u32 {
        let around = among.iter().filter(|d| d.0 <= at && at < d.1);
        around.min_by_key(|d| d.1 - d.0).map_or(NO, |d| d.2)
    }

    fn func(&mut self, before: &Before) -> Func {
        let at = self.toks[self.i].at;
        let name = self.text(1).into();
        let h = Parser::new(&text_of(self.head().0)).header(&["fn"]);
        Func {
            name,
            decl: self.decl(at, &self.rules.fns),
            generics: h.generics,
            params: h.params,
            method: h.method,
            ret: h.ret.unwrap_or(Written::Tuple(vec![])),
            is_async: before.is_async,
            body: NO,
        }
    }

    /// `m!(…);` or `m! { … }`
    fn call(&mut self) -> Option<(Path, Vec<Token>)> {
        let mut j = 0;
        while is_word(self.text(j)) || matches!(self.text(j), "::" | "$crate") {
            j += 1;
        }
        if j == 0 || self.text(j) != "!" || !opens(self.text(j + 1)) {
            return None;
        }
        let path = types::path(&text_of(&self.toks[self.i..self.i + j]));
        let end = past(self.toks, self.i + j + 1);
        let given = self.toks.get(self.i + j + 2..end - 1)?.to_vec();
        self.i = end;
        Some((path, given))
    }

    fn members(mut self) -> Members {
        let mut out = Members::default();
        while self.i < self.toks.len() {
            let before = self.before();
            match self.text(0) {
                "fn" => {
                    let f = self.func(&before);
                    if !before.dead {
                        out.fns.push(f);
                    }
                }
                "type" => {
                    let name = self.text(1).into();
                    let h = Parser::new(&text_of(self.head().0)).header(&["type"]);
                    out.types.push(Assoc {
                        name,
                        bounds: h.bounds,
                        value: h.value,
                    });
                }
                "const" => {
                    let (name, ty) = self.constant();
                    out.consts.push((name, ty, NO));
                }
                _ => match self.call() {
                    Some(call) => out.calls.push(call),
                    None => self.i += 1,
                },
            }
        }
        out
    }

    /// `const NAME: T = …;`
    fn constant(&mut self) -> (Name, Written) {
        self.i += 1;
        while matches!(self.text(0), "mut" | "ref") {
            self.i += 1;
        }
        let name = self.text(0).into();
        let from = self.i + 1;
        while self.i < self.toks.len() && self.text(0) != ";" {
            self.i = past(self.toks, self.i);
        }
        let ty = match self.toks.get(from).map(|t| &*t.text) {
            Some(":") => types::ty(&text_of(&self.toks[from + 1..self.i])),
            _ => Written::Any,
        };
        self.i += 1;
        (name, ty)
    }

    fn fields(&self, body: &[Token], tuple: bool) -> Vec<(Name, Written)> {
        let mut out = Vec::new();
        for part in split(body) {
            let mut r = Reading {
                toks: part,
                i: 0,
                rules: self.rules,
            };
            r.before();
            let rest = &part[r.i..];
            if tuple {
                out.push((out.len().to_string().into(), types::ty(&text_of(rest))));
            } else if rest.len() > 2 {
                out.push((
                    rest[0].text.as_ref().into(),
                    types::ty(&text_of(&rest[2..])),
                ));
            }
        }
        out
    }

    fn data(&mut self, before: Before) -> Data {
        let is_enum = self.text(0) == "enum";
        let at = self.toks[self.i].at;
        let decl = self.decl(at, &self.rules.classes);
        let name: Name = self.text(1).into();
        let (head, body) = self.head();
        let h = Parser::new(&text_of(head)).header(&["struct", "enum", "union"]);
        let mut variants = Vec::new();
        if is_enum {
            for part in split(body) {
                let mut r = Reading {
                    toks: part,
                    i: 0,
                    rules: self.rules,
                };
                r.before();
                let Some(name) = part.get(r.i) else {
                    continue;
                };
                let tuple = r.text(1) == "(";
                let inside = part.get(r.i + 2..part.len() - 1).unwrap_or(&[]);
                let has = tuple || r.text(1) == "{";
                variants.push(Variant {
                    name: name.text.as_ref().into(),
                    decl: NO,
                    fields: if has {
                        self.fields(inside, tuple)
                    } else {
                        Vec::new()
                    },
                    tuple,
                });
            }
        } else {
            let open = head.iter().position(|t| &*t.text == "(");
            let tuple = open.filter(|_| body.is_empty());
            let inside = tuple.map_or(body, |o| &head[o + 1..past(head, o) - 1]);
            variants.push(Variant {
                name: name.clone(),
                decl,
                fields: self.fields(inside, tuple.is_some()),
                tuple: tuple.is_some(),
            });
        }
        Data {
            name,
            decl,
            generics: h.generics,
            is_enum,
            variants,
            derives: before.derives,
        }
    }

    fn within(&self, toks: &'a [Token]) -> Reading<'a> {
        Reading {
            toks,
            i: 0,
            rules: self.rules,
        }
    }

    fn items(mut self) -> Made {
        let mut out = Made::default();
        while self.i < self.toks.len() {
            let before = self.before();
            let live = !before.dead;
            let mut put = |name: Name, what: What| {
                out.items.push(Item {
                    name,
                    public: true,
                    live,
                    what,
                });
            };
            match self.text(0) {
                "fn" => {
                    let f = self.func(&before);
                    put(f.name.clone(), What::Fn(f));
                }
                "struct" | "enum" | "union" if is_word(self.text(1)) => {
                    let d = self.data(before);
                    put(d.name.clone(), What::Data(d));
                }
                "trait" => {
                    let at = self.toks[self.i].at;
                    let name: Name = self.text(1).into();
                    let (head, body) = self.head();
                    let h = Parser::new(&text_of(head)).header(&["trait"]);
                    let m = self.within(body).members();
                    put(
                        name,
                        What::Trait(Trait {
                            decl: self.decl(at, &self.rules.classes),
                            generics: h.generics,
                            supers: h.bounds,
                            types: m.types,
                            consts: m.consts,
                            fns: m.fns,
                        }),
                    );
                }
                "impl" => {
                    let at = self.toks[self.i].at;
                    let (head, body) = self.head();
                    let h = Parser::new(&text_of(head)).header(&["impl"]);
                    let m = self.within(body).members();
                    put(
                        "".into(),
                        What::Impl(Impl {
                            decl: self.decl(at, &self.rules.classes),
                            generics: h.generics,
                            of: h.of,
                            target: h.target.unwrap_or(Written::Any),
                            types: m.types,
                            consts: m.consts,
                            fns: m.fns,
                            calls: Vec::new(),
                        }),
                    );
                }
                "type" => {
                    let name = self.text(1).into();
                    let h = Parser::new(&text_of(self.head().0)).header(&["type"]);
                    put(
                        name,
                        What::Alias(h.generics, h.value.unwrap_or(Written::Any)),
                    );
                }
                "const" | "static" => {
                    let (name, ty) = self.constant();
                    put(name, What::Const(ty, NO));
                }
                "macro_rules" | "mod" => {
                    self.i += 1;
                    self.head();
                }
                "use" => {
                    self.i += 1;
                    let from = self.i;
                    while self.i < self.toks.len() && self.text(0) != ";" {
                        self.i += 1;
                    }
                    imports(
                        &self.toks[from..self.i],
                        &mut Path::default(),
                        &mut out.uses,
                    );
                }
                _ => match self.call() {
                    Some(call) => out.calls.push(call),
                    None => self.i += 1,
                },
            }
        }
        out
    }
}

/// `a::{b, c as d, e::*}`
fn imports(toks: &[Token], base: &mut Path, out: &mut Vec<Use>) {
    let depth = base.segs.len();
    let mut name: Option<Name> = None;
    let mut i = 0;
    while let Some(t) = toks.get(i) {
        match &*t.text {
            "::" => base.global |= i == 0 && depth == 0,
            "{" => {
                for part in split(&toks[i + 1..past(toks, i) - 1]) {
                    imports(part, base, out);
                }
                base.segs.truncate(depth);
                return;
            }
            "*" => name = Some("*".into()),
            "as" => {
                name = toks.get(i + 1).map(|t| t.text.as_ref().into());
                break;
            }
            "self" if depth > 0 => {}
            word => base.segs.push(Seg {
                name: word.into(),
                ..Seg::default()
            }),
        }
        i += 1;
    }
    out.push(Use {
        path: base.clone(),
        name: name.unwrap_or_else(|| base.last().into()),
        public: true,
        live: true,
    });
    base.segs.truncate(depth);
}

pub fn items(toks: &[Token], rules: &Rules) -> Made {
    Reading { toks, i: 0, rules }.items()
}

pub fn members(toks: &[Token], rules: &Rules) -> Members {
    Reading { toks, i: 0, rules }.members()
}

/// `$crate` seen from another crate.
pub fn root(toks: &mut [Token], name: &str) {
    for t in toks.iter_mut().filter(|t| &*t.text == "$crate") {
        t.text = name.into();
    }
}
