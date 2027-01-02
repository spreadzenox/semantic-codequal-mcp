//! PHP: types live in docblocks as much as in the code.
use crate::doc::{Doc, Method};
use crate::rules::{Bare, Each, Rules, BASE};
use crate::written::{When, Written};
use sci_uast::{Lang, Op};

pub const RULES: Rules = Rules {
    lang: Lang::Php,
    block_scope: false,
    assign_declares: true,
    shared_module: true,
    bare_import: Bare::Last,
    each: Each::KeyValue,
    constructors: &["__construct"],
    // The global namespace; `X\foo` falls back to it.
    builtins: "",
    natives: [
        "string",
        "int",
        "float",
        "bool",
        "string",
        "array",
        "array",
        "array",
        "Generator",
        "Closure",
    ],
    sigil: true,
    narrows: true,
    open_modules: true,
    private_imports: true,
    outer_spaces: false,
    inherits_types: true,
    folds: true,
    guards: true,
    implements: "implements",
    invoke: "__invoke",
    iterate: &["getIterator", "current"],
    index: "offsetGet",
    any_member: &["__call", "__callStatic"],
    written: |text| types(text).0,
    doc: Some(doc),
    ..BASE
};

/// Spelling of the member at the end of `text`, `after` being what follows it:
/// `$name` for a property, `name` for a method or a constant.
pub fn member(text: &str, name: &str, after: &str) -> String {
    let before = text.strip_suffix(name).unwrap_or("").trim_end();
    let stored = before.ends_with('$') || before.ends_with("->") && !after.trim_start().starts_with('(');
    format!("{}{name}", if stored { "$" } else { "" })
}

/// `require 'x.php'`, which is an import without names.
pub fn includes(text: &str) -> bool {
    let word = text.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
    matches!(
        word.to_ascii_lowercase().as_str(),
        "include" | "include_once" | "require" | "require_once"
    )
}

/// The class a quoted text names, when it has a namespace.
pub fn class_text(text: &str) -> Option<String> {
    let name = text.trim_matches(['\'', '"']).replace("\\\\", "\\");
    let name = name.trim_start_matches('\\');
    let word = |w: &str| {
        w.starts_with(char::is_uppercase) && w.chars().all(|c| c.is_alphanumeric() || c == '_')
    };
    (name.contains('\\') && name.split('\\').all(word)).then(|| name.replace('\\', "."))
}

/// What a quoted text says, without its quotes: in single quotes only
/// `\\` and `\'` escape, in double quotes the same two and `\"`.
pub fn literal(text: &str) -> String {
    let text = text.trim();
    let Some(quote) = text.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
        return text.to_owned();
    };
    let inner = text.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote)).unwrap_or(text);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(next) if next == '\\' || next == quote => out.push(next),
                Some('n') if quote == '"' => out.push('\n'),
                Some('t') if quote == '"' => out.push('\t'),
                Some('r') if quote == '"' => out.push('\r'),
                Some(next) if quote == '"' && next == '$' => out.push(next),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Does the text of a constructor parameter, before its name, make it a field?
pub fn promoted(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|w| {
        matches!(
            w.to_ascii_lowercase().as_str(),
            "public" | "protected" | "private" | "readonly"
        )
    })
}

/// A type the language itself names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Word {
    Literal(Op),
    List,
    Map,
    /// Says nothing useful.
    Any,
    /// The class it is written in; that of the receiver.
    This,
    Receiver,
    /// The name of a class.
    ClassName,
}

pub fn word(name: &str, args: usize) -> Option<Word> {
    Some(match name.to_ascii_lowercase().as_str() {
        "class-string" | "interface-string" if args == 1 => Word::ClassName,
        "string" | "non-empty-string" | "non-falsy-string" | "truthy-string" | "numeric-string" | "literal-string"
        | "lowercase-string" | "callable-string" | "class-string" | "interface-string" | "trait-string"
        | "enum-string" | "html-escaped-string" | "non-empty-lowercase-string" => Word::Literal(Op::Str),
        "int" | "integer" | "positive-int" | "negative-int" | "non-negative-int" | "non-positive-int"
        | "non-zero-int" | "int-mask" | "int-mask-of" => Word::Literal(Op::Int),
        "float" | "double" => Word::Literal(Op::Float),
        "bool" | "boolean" | "true" => Word::Literal(Op::Bool),
        // `Foo|false` is the old way to write `?Foo`.
        "false" | "null" | "void" | "never" | "never-return" | "never-returns" | "no-return" => {
            Word::Literal(Op::Null)
        }
        "array" | "non-empty-array" | "iterable" | "list" | "non-empty-list" | "associative-array" => {
            if args == 2 {
                Word::Map
            } else {
                Word::List
            }
        }
        "self" => Word::This,
        "static" | "$this" => Word::Receiver,
        "mixed" | "object" | "callable" | "scalar" | "resource" | "numeric" | "array-key" | "key-of" | "value-of"
        | "pure-callable" | "closed-resource" | "open-resource" | "empty" | "non-empty-mixed" => Word::Any,
        _ => return None,
    })
}

/// Types the code gives in a form the docblock usually says better.
pub fn vague(written: &Written) -> bool {
    match written {
        Written::Named(name, args) => {
            args.is_empty()
                && matches!(
                    name.trim_start_matches('\\').to_ascii_lowercase().as_str(),
                    "array" | "iterable" | "object" | "mixed" | "callable" | "closure" | "traversable" | "iterator"
                        | "generator" | "iteratoraggregate" | "string" | "arrayaccess"
                )
        }
        Written::Or(parts) => parts.iter().any(vague),
        Written::Unknown => true,
        _ => false,
    }
}

/// The type at the start of `text`, and the rest.
pub fn types(text: &str) -> (Written, &str) {
    let mut p = Parser { text, at: 0, depth: 0 };
    let out = p.union();
    (out, &text[p.at..])
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn space(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    /// `sign` next, blanks allowed before it.
    fn eat(&mut self, sign: &str) -> bool {
        let rest = self.rest().trim_start();
        let yes = rest.starts_with(sign);
        if yes {
            self.at = self.text.len() - rest.len() + sign.len();
        }
        yes
    }

    fn word(&mut self) -> String {
        let rest = self.rest();
        let mut end = 0;
        for (i, c) in rest.char_indices() {
            let dash = c == '-'
                && end > 0
                && rest[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic());
            if !(c.is_alphanumeric() || c == '_' || c == '\\' || dash) {
                break;
            }
            end = i + c.len_utf8();
        }
        let word = rest[..end].to_owned();
        self.at += end;
        word
    }

    fn union(&mut self) -> Written {
        if self.depth > 30 {
            self.at = self.text.len();
            return Written::Unknown;
        }
        self.depth += 1;
        self.eat("|");
        let mut parts = vec![self.postfix()];
        loop {
            if self.eat("|") {
                parts.push(self.postfix());
                continue;
            }
            // `A&B`, not `A &$byReference`.
            let rest = self.rest().trim_start();
            let both = rest.strip_prefix('&').map(str::trim_start);
            if both.is_some_and(|r| !r.starts_with(['$', '.', '&'])) && self.eat("&") {
                // Either may have the member that is asked for.
                parts.push(self.postfix());
                continue;
            }
            break;
        }
        self.depth -= 1;
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Written::Or(parts)
        }
    }

    fn postfix(&mut self) -> Written {
        let mut out = self.primary();
        while self.rest().starts_with('[') {
            self.at += 1;
            if self.eat("]") {
                out = Written::Named("list".into(), vec![out]);
            } else {
                // `T[K]`
                self.union();
                self.eat("]");
                out = Written::Unknown;
            }
        }
        out
    }

    /// Entries up to `close`: types, or `key: type`.
    fn entries(&mut self, close: &str) -> (Vec<Written>, bool) {
        let (mut out, mut keyed) = (Vec::new(), false);
        while !self.eat(close) && !self.rest().trim().is_empty() {
            let before = self.at;
            if self.eat(",") {
                continue;
            }
            if self.eat("...") {
                // `...$rest`, or an open shape.
                if self.rest().trim_start().starts_with(['}', ',', '<']) {
                    keyed = true;
                    if self.eat("<") {
                        self.entries(">");
                    }
                    continue;
                }
            }
            for variance in ["covariant ", "contravariant "] {
                self.eat(variance);
            }
            let mut one = self.union();
            if self.eat("?:") || !self.rest().trim_start().starts_with("::") && self.eat(":") {
                keyed = true;
                one = self.union();
            }
            // `T $name = default`, `T &...$name` of a callable.
            self.space();
            while !self.rest().is_empty() && !self.rest().starts_with([',', '}', ')', '>']) {
                self.at += self.rest().chars().next().map_or(0, char::len_utf8);
            }
            out.push(one);
            if self.at == before {
                self.at += self.rest().chars().next().map_or(0, char::len_utf8);
            }
        }
        (out, keyed)
    }

    fn primary(&mut self) -> Written {
        self.space();
        if self.eat("?") {
            return Written::Or(vec![self.postfix(), Written::Null]);
        }
        if self.eat("(") {
            let subject = variable(self.rest()).map(str::to_owned);
            let first = self.union();
            // `($x is T ? A : B)`: one or the other.
            self.space();
            if self.rest().starts_with("is ") {
                self.at += 3;
                let not = self.eat("not ");
                self.space();
                let text = self.rest().starts_with(['\'', '"']);
                let when = Some(self.union()).filter(|_| !text).as_ref().and_then(when);
                self.eat("?");
                let yes = self.union();
                self.eat(":");
                let no = self.union();
                self.eat(")");
                return match (subject, when) {
                    (Some(param), Some(when)) => {
                        Written::Depends(param, when, Box::new(if not { [no, yes] } else { [yes, no] }))
                    }
                    _ => Written::Or(vec![yes, no]),
                };
            }
            self.eat(")");
            return first;
        }
        let next = self.rest().chars().next();
        match next {
            Some(quote @ ('\'' | '"')) => {
                self.at += 1;
                self.at += self.rest().find(quote).map_or(self.rest().len(), |i| i + 1);
                return Written::Named("string".into(), vec![]);
            }
            Some('$') => {
                self.at += 1;
                return match self.word().as_str() {
                    "this" => Written::Named("$this".into(), vec![]),
                    _ => Written::Unknown,
                };
            }
            Some(c) if c.is_ascii_digit() || c == '-' => {
                self.at += 1;
                self.word();
                return Written::Named("int".into(), vec![]);
            }
            Some('*') => {
                self.at += 1;
                return Written::Unknown;
            }
            _ => {}
        }
        let written = self.word();
        if written.is_empty() {
            return Written::Unknown;
        }
        let absolute = written.starts_with('\\');
        let mut name = written.trim_matches('\\').replace('\\', ".");
        if absolute {
            name.insert(0, '\\');
        }
        if self.rest().starts_with("::") {
            // A constant, or a family of them.
            self.at += 2;
            while self.rest().starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '*') {
                self.at += 1;
            }
            return Written::Unknown;
        }
        let mut args = Vec::new();
        if self.rest().starts_with('<') {
            self.at += 1;
            args = self.entries(">").0;
        } else if self.rest().starts_with('{') {
            self.at += 1;
            let (values, keyed) = self.entries("}");
            if name.eq_ignore_ascii_case("object") {
                return Written::Unknown;
            }
            return if keyed || values.is_empty() {
                let mut each: Vec<Written> = Vec::new();
                values.into_iter().for_each(|v| {
                    if !each.contains(&v) {
                        each.push(v);
                    }
                });
                let value = if each.len() == 1 { each.remove(0) } else { Written::Or(each) };
                Written::Named("list".into(), vec![value])
            } else {
                Written::Tuple(values)
            };
        }
        let callable = matches!(
            name.trim_start_matches('\\').to_ascii_lowercase().as_str(),
            "callable" | "closure" | "pure-callable" | "pure-closure"
        );
        if callable && self.rest().starts_with('(') {
            self.at += 1;
            let params = self.entries(")").0;
            let ret = if self.eat(":") { self.postfix() } else { Written::Unknown };
            return Written::Function(params, Box::new(ret));
        }
        match name.to_ascii_lowercase().as_str() {
            "null" | "void" | "never" => Written::Null,
            _ => Written::Named(name, args),
        }
    }
}

/// The tests of `($x is T ? A : B)` that a type settles.
fn when(test: &Written) -> Option<When> {
    match test {
        Written::Null => Some(When::Null),
        Written::Named(name, args) => match (name.to_ascii_lowercase().as_str(), args.len()) {
            ("array", 0) => Some(When::List),
            ("string", 0) => Some(When::Text),
            ("class-string", 1) => Some(When::Class),
            _ => None,
        },
        _ => None,
    }
}

fn identifier(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    text.split_at(end)
}

/// `$name` at the start of `text`, after `&` and `...`.
fn variable(text: &str) -> Option<&str> {
    let text = text.trim_start_matches(['&', '.', ' ', '\t', '\n']);
    let name = identifier(text.strip_prefix('$')?).0;
    (!name.is_empty()).then_some(name)
}

/// The type of a tag, even written after the name: `@param $x Foo`.
fn named_type(text: &str) -> (Written, Option<&str>) {
    if let Some(name) = variable(text) {
        let after = text[text.find('$').map_or(0, |i| i + 1 + name.len())..].trim_start();
        let looks = after.starts_with(|c: char| c == '\\' || c.is_uppercase()) && !after.contains(' ');
        let written = if looks { types(after).0 } else { Written::Unknown };
        return (written, Some(name));
    }
    let (written, rest) = types(text);
    (written, variable(rest))
}

fn method(text: &str) -> Option<Method> {
    let text = text.trim_start();
    let called = |text: &str| -> Option<(String, usize)> {
        let trimmed = text.trim_start();
        let (name, rest) = identifier(trimmed);
        (!name.is_empty() && rest.starts_with('('))
            .then(|| (name.to_owned(), text.len() - rest.len() + 1))
    };
    let mut of_class = false;
    let mut rest = text;
    let mut ret = None;
    // `static T f()`, `static f()`, `T f()`, `f()`
    if let Some(after) = rest.strip_prefix("static ") {
        if called(after).is_none() {
            (of_class, rest) = (true, after);
        }
    }
    let (name, at) = match called(rest) {
        Some(found) => found,
        None => {
            let (written, after) = types(rest);
            ret = Some(written);
            rest = after;
            called(rest)?
        }
    };
    let mut params = Vec::new();
    let list = &rest[at..];
    let end = list.rfind(')').unwrap_or(list.len());
    let mut left = list[..end].trim();
    while !left.is_empty() && params.len() < 32 {
        let (written, after) = if left.starts_with(['$', '&', '.']) {
            (None, left)
        } else {
            let (w, r) = types(left);
            (Some(w), r)
        };
        let name = variable(after).unwrap_or("").to_owned();
        let end = after.find(',').unwrap_or(after.len());
        let optional = after[..end].contains(['=', '.']);
        params.push((name, written, optional));
        left = after[end..].trim_start_matches(',').trim_start();
    }
    Some(Method { name, of_class, params, ret })
}

/// Read a docblock. `@phpstan-` and `@psalm-` tags are more precise and win.
pub fn doc(comment: &str) -> Doc {
    let mut out = Doc::default();
    if !comment.contains('@') {
        return out;
    }
    let body = comment.trim_start_matches("/**").trim_end_matches("*/");
    let mut tags: Vec<String> = Vec::new();
    for line in body.lines() {
        let line = line.trim().trim_start_matches('*').trim();
        if line.starts_with('@') {
            tags.push(line.to_owned());
        } else if let Some(last) = tags.last_mut() {
            last.push(' ');
            last.push_str(line);
        }
    }
    let mut strong_return = false;
    for tag in &tags {
        let (word, text) = tag[1..]
            .split_once(|c: char| c.is_whitespace())
            .unwrap_or((&tag[1..], ""));
        let text = text.trim();
        let plain = word.trim_start_matches("psalm-").trim_start_matches("phpstan-");
        let strong = plain.len() != word.len();
        match plain {
            "template" | "template-covariant" | "template-contravariant" => {
                let name = identifier(text).0;
                if !name.is_empty() && !out.vars.iter().any(|v| v == name) {
                    out.vars.push(name.to_owned());
                }
            }
            "param" => {
                if let (written, Some(name)) = named_type(text) {
                    match out.params.iter_mut().find(|p| p.0 == name) {
                        Some(slot) if strong => slot.1 = written,
                        Some(_) => {}
                        None => out.params.push((name.to_owned(), written)),
                    }
                }
            }
            "return" if !text.is_empty() && (out.ret.is_none() || strong && !strong_return) => {
                out.ret = Some(types(text).0);
                strong_return = strong;
            }
            "var" | "type" if !text.is_empty() => {
                let (written, name) = named_type(text);
                let name = name.map(str::to_owned);
                match out.values.iter_mut().find(|v| v.0 == name) {
                    Some(slot) if strong => slot.1 = written,
                    Some(_) => {}
                    None => out.values.push((name, written)),
                }
            }
            "extends" | "implements" | "use" | "template-extends" | "template-implements" | "template-use" => {
                out.bases.push(types(text).0)
            }
            "mixin" => out.mixins.push(types(text).0),
            "property" | "property-read" | "property-write" => {
                if let (written, Some(name)) = named_type(text) {
                    out.fields.push((name.to_owned(), written));
                }
            }
            "method" => out.methods.extend(method(text)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Written::*, *};

    fn n(name: &str, args: Vec<Written>) -> Written {
        Named(name.into(), args)
    }

    #[test]
    fn types_of_docblocks() {
        let foo = || n("Foo", vec![]);
        for (text, expected, rest) in [
            ("Foo $x text", foo(), " $x text"),
            ("?\\App\\User $x", Or(vec![n("\\App.User", vec![]), Null]), " $x"),
            ("Foo|null the rest", Or(vec![foo(), Null]), " the rest"),
            ("Foo | Bar $x", Or(vec![foo(), n("Bar", vec![])]), " $x"),
            ("Foo &$x", foo(), " &$x"),
            ("Foo&Bar $x", Or(vec![foo(), n("Bar", vec![])]), " $x"),
            ("Foo[]", n("list", vec![foo()]), ""),
            ("(Foo|Bar)[] x", n("list", vec![Or(vec![foo(), n("Bar", vec![])])]), " x"),
            ("array<int, Foo> $x", n("array", vec![n("int", vec![]), foo()]), " $x"),
            ("non-empty-list<Foo>", n("non-empty-list", vec![foo()]), ""),
            ("callable(Foo $a, int ...$b): Bar", Function(vec![foo(), n("int", vec![])], n("Bar", vec![]).into()), ""),
            ("array{a: Foo, 'b'?: Foo}", n("list", vec![foo()]), ""),
            ("array{Foo, int}", Tuple(vec![foo(), n("int", vec![])]), ""),
            ("($x is true ? Foo : Bar)", Or(vec![foo(), n("Bar", vec![])]), ""),
            ("Foo::BAR_* $x", Unknown, " $x"),
            ("$this", n("$this", vec![]), ""),
            ("- a list item", n("int", vec![]), " a list item"),
        ] {
            assert_eq!(types(text), (expected, rest), "{text}");
        }
    }

    #[test]
    fn tags() {
        let d = doc("/**\n * Text.\n *\n * @template T of Foo\n * @param array<\n *   int, T> $xs\n * @param $y\n * @phpstan-return T\n * @return mixed\n * @method static Foo make(int $a, $b = 1)\n * @method bar()\n * @property-read Foo $foo\n */");
        assert_eq!(d.vars, ["T"]);
        assert_eq!(d.params[0].1, n("array", vec![n("int", vec![]), n("T", vec![])]));
        assert_eq!(d.ret, Some(n("T", vec![])));
        assert!(d.methods[0].of_class && d.methods[0].params[1].2);
        assert_eq!(d.methods[1].name, "bar");
        assert_eq!(d.fields[0].0, "foo");
        assert_eq!(doc("/** @var Foo $x */").values, [(Some("x".into()), n("Foo", vec![]))]);
    }

    #[test]
    fn nothing_makes_it_loop_or_panic() {
        for text in ["", "<", "array<", "array{", "(", "é<ü", "'", "a::", "callable(", "|", "[", "array{a:", "?"] {
            types(text);
            doc(&format!("/** @method {text}\n@param {text}\n@return {text} */"));
        }
        types(&"(".repeat(5000));
        types(&"A<".repeat(5000));
    }
}
