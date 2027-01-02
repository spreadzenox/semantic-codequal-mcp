//! Go.
use crate::rules::{Bare, Each, Rules, BASE};
use crate::unit::{Name, Unit};
use crate::written::Written;
use sci_uast::Lang;
use std::collections::{HashMap, HashSet};

pub const RULES: Rules = Rules {
    lang: Lang::Go,
    self_param: true,
    fixed_types: true,
    shared_module: true,
    bare_import: Bare::Last,
    each: Each::IndexFirst,
    builtins: "builtin",
    // Slices, maps, channels and functions have no methods.
    natives: [
        "builtin.string",
        "builtin.int",
        "builtin.float64",
        "builtin.bool",
        "",
        "",
        "",
        "",
        "",
        "",
    ],
    module_of,
    written: parse,
    ..BASE
};

pub const MANIFEST: &str = "go.mod";

/// A `go.mod` as a unit without code: its module is the one it declares.
pub fn manifest(path: &str, text: &str) -> Unit {
    Unit {
        manifest: true,
        ..Unit::new(Lang::Go, path, &module_path(text).unwrap_or_default(), false)
    }
}

/// Gives the packages of a project the names others import them by.
pub fn name_modules(units: &mut [Unit]) {
    let is_manifest = |u: &Unit| u.lang == Lang::Go && u.manifest;
    let roots: HashMap<String, Name> = units
        .iter()
        .filter(|u| is_manifest(u) && !u.library && !u.module.is_empty())
        .map(|u| (super::dir(&u.path).to_owned(), u.module.clone()))
        .collect();
    let none = HashSet::new();
    for unit in units.iter_mut() {
        if unit.lang != Lang::Go || is_manifest(unit) {
            continue;
        }
        let path = unit.path.clone();
        let mut dir = super::dir(&path);
        let mut root = roots.get(dir);
        while !unit.library && root.is_none() && !dir.is_empty() {
            dir = super::dir(dir);
            root = roots.get(dir);
        }
        let mut module = module_of(&path, &none);
        if let Some(root) = root.filter(|_| !unit.library) {
            let below = module_of(path[dir.len()..].trim_start_matches('/'), &none);
            module = [&**root, &below].join(".").trim_end_matches('.').to_owned();
        }
        if unit.apart {
            module.push_str("_test");
        }
        unit.module = module.into();
    }
}

/// The directory. In the module cache it holds a version, `x@v1.2.0/y`, and
/// `!a` for `A`.
fn module_of(path: &str, _: &HashSet<&str>) -> String {
    let mut out = String::new();
    for part in super::dir(path).split('/') {
        if !out.is_empty() {
            out.push('.');
        }
        let mut upper = false;
        for c in part.split('@').next().unwrap_or(part).chars() {
            match c {
                '!' => upper = true,
                c if upper => {
                    out.extend(c.to_uppercase());
                    upper = false;
                }
                c => out.push(c),
            }
        }
    }
    out
}

/// `module example.com/a/b` of a `go.mod`, spelled as the tree spells imports.
fn module_path(text: &str) -> Option<String> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("module"))?;
    let path = line.split("//").next()?.trim().trim_matches(['"', '`']);
    (!path.is_empty()).then(|| path.replace('/', "."))
}

/// `pkg.Name` in a source: the names a file uses its imports by.
pub fn qualifiers(source: &str) -> HashSet<&str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = HashSet::new();
    for (dot, _) in source.match_indices('.') {
        if source[dot + 1..].starts_with(char::is_uppercase) {
            let head = &source[..dot];
            let start = head
                .char_indices()
                .rev()
                .take_while(|(_, c)| word(*c))
                .last()
                .map_or(dot, |(i, _)| i);
            if start < dot && !head[..start].ends_with('.') {
                out.insert(&head[start..]);
            }
        }
    }
    out
}

/// Names the package at `path` may bear, likeliest first. The package clause
/// decides, and the file that imports it does not repeat it.
pub fn package_names(path: &str) -> Vec<String> {
    let version = |s: &str| {
        s.strip_prefix('v')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut out: Vec<String> = Vec::new();
    let segments: Vec<&str> = path.split('.').collect();
    let mut from = segments.len();
    while from > 0 && out.len() < 12 {
        from -= 1;
        let last = segments[from];
        let mut add = |name: String| {
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        };
        add(last.to_owned());
        let bare = last.trim_start_matches("go-").trim_start_matches("golang-");
        let bare = bare.trim_end_matches("-go").trim_end_matches("-golang");
        add(bare.to_owned());
        add(bare.replace('-', ""));
        add(bare.replace('-', "_"));
        if let Some((head, tail)) = bare.split_once('-') {
            add(tail.replace('-', ""));
            add(head.to_owned());
        }
        if !version(last) && last != "go" {
            break;
        }
    }
    out
}

const SYSTEMS: &[&str] = &[
    "aix", "android", "darwin", "dragonfly", "freebsd", "illumos", "ios", "js", "netbsd",
    "openbsd", "plan9", "solaris", "wasip1", "windows", "linux",
];
const MACHINES: &[&str] = &[
    "386", "amd64", "arm", "arm64", "loong64", "mips", "mips64", "mips64le", "mipsle",
    "ppc64", "ppc64le", "riscv64", "s390x", "wasm",
];

/// Held back for other systems by its name or a `//go:build` line: its
/// definitions are variants of the ones written for this system.
pub fn constrained(path: &str, source: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.trim_end_matches(".go").trim_end_matches("_test");
    if name.split('_').skip(1).any(|p| SYSTEMS.contains(&p) || MACHINES.contains(&p)) {
        return true;
    }
    source.lines().take_while(|l| !l.starts_with("package ")).any(|l| l.strip_prefix("//go:build ").is_some())
}

/// Built on linux/amd64? Files for other systems define the same names again.
pub fn built(path: &str, source: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.trim_end_matches(".go").trim_end_matches("_test");
    let mut parts: Vec<&str> = name.split('_').skip(1).collect();
    if parts.last().is_some_and(|p| MACHINES.contains(p)) && parts.pop() != Some("amd64") {
        return false;
    }
    if parts.last().is_some_and(|p| SYSTEMS.contains(p) && *p != "linux") {
        return false;
    }
    let constraint = source
        .lines()
        .take_while(|l| !l.starts_with("package "))
        .find_map(|l| l.strip_prefix("//go:build "));
    constraint.is_none_or(|c| {
        let mut p = Constraint { rest: c, depth: 0 };
        p.any()
    })
}

struct Constraint<'a> {
    rest: &'a str,
    depth: u32,
}

impl Constraint<'_> {
    fn eat(&mut self, sign: &str) -> bool {
        self.rest = self.rest.trim_start();
        let rest = self.rest.strip_prefix(sign);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn any(&mut self) -> bool {
        let mut out = self.all();
        while self.eat("||") {
            out |= self.all();
        }
        out
    }

    fn all(&mut self) -> bool {
        let mut out = self.one();
        while self.eat("&&") {
            out &= self.one();
        }
        out
    }

    fn one(&mut self) -> bool {
        self.depth += 1;
        if self.depth > 50 {
            return false;
        }
        if self.eat("!") {
            return !self.one();
        }
        if self.eat("(") {
            let out = self.any();
            self.eat(")");
            return out;
        }
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        matches!(word, "linux" | "amd64" | "unix" | "gc" | "cgo") || word.starts_with("go1.")
    }
}

/// A type as Go writes it. A struct or an interface without a name is
/// `struct@N`, N being where it starts in `text`.
pub fn parse(text: &str) -> Written {
    let mut p = Parser {
        text,
        at: 0,
        depth: 0,
    };
    p.union()
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: u32,
}

impl Parser<'_> {
    fn rest(&mut self) -> &str {
        loop {
            let rest = &self.text[self.at..];
            let trimmed = rest.trim_start();
            self.at += rest.len() - trimmed.len();
            let end = if trimmed.starts_with("//") {
                trimmed.find('\n')
            } else if trimmed.starts_with("/*") {
                trimmed.find("*/").map(|e| e + 2)
            } else {
                return &self.text[self.at..];
            };
            self.at += end.unwrap_or(trimmed.len());
        }
    }

    fn eat(&mut self, sign: &str) -> bool {
        let yes = self.rest().starts_with(sign);
        self.at += if yes { sign.len() } else { 0 };
        yes
    }

    fn word(&mut self) -> String {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let word = rest[..end].to_owned();
        self.at += end;
        word
    }

    /// Past the bracket that closes the one just read.
    fn skip(&mut self) {
        let mut depth = 1;
        let mut quote = None;
        let rest = &self.text[self.at..];
        for (i, c) in rest.char_indices() {
            match (quote, c) {
                (Some(q), c) if q == c => quote = None,
                (Some(_), _) => {}
                (None, '"' | '`') => quote = Some(c),
                (None, '{' | '[' | '(') => depth += 1,
                (None, '}' | ']' | ')') => {
                    depth -= 1;
                    if depth == 0 {
                        self.at += i + 1;
                        return;
                    }
                }
                _ => {}
            }
        }
        self.at = self.text.len();
    }

    fn union(&mut self) -> Written {
        let first = self.one();
        if !self.eat("|") {
            return first;
        }
        let mut parts = vec![first, self.one()];
        while self.eat("|") {
            parts.push(self.one());
        }
        Written::Or(parts)
    }

    fn one(&mut self) -> Written {
        self.depth += 1;
        let out = if self.depth > 60 {
            self.at = self.text.len();
            Written::Unknown
        } else {
            self.primary()
        };
        self.depth -= 1;
        out
    }

    fn primary(&mut self) -> Written {
        while self.eat("*") || self.eat("~") || self.eat("...") {}
        let named = |name: &str, args| Written::Named(name.to_owned(), args);
        if self.eat("(") {
            let mut inside = self.list();
            return match inside.len() {
                0 => Written::Null,
                1 => inside.remove(0),
                _ => Written::Tuple(inside),
            };
        }
        if self.eat("<-") {
            return self.one();
        }
        if self.eat("[") {
            if !self.eat("]") {
                self.skip();
            }
            return named("[]", vec![self.one()]);
        }
        self.rest();
        let start = self.at;
        let mut name = self.word();
        match name.as_str() {
            "" => return Written::Unknown,
            "map" if self.eat("[") => {
                let key = self.union();
                self.eat("]");
                return named("map", vec![key, self.one()]);
            }
            "chan" => {
                self.eat("<-");
                return named("chan", vec![self.one()]);
            }
            "func" => {
                if !self.eat("(") {
                    return Written::Unknown;
                }
                let inside = self.list();
                let rest = self.rest();
                let returns = rest.starts_with(|c: char| c.is_alphabetic() || "_*[(<".contains(c));
                let ret = if returns { self.one() } else { Written::Null };
                return Written::Function(inside, Box::new(ret));
            }
            "struct" | "interface" if self.eat("{") => {
                if self.eat("}") {
                    return named("any", vec![]);
                }
                self.skip();
                return Written::Named(format!("struct@{start}"), vec![]);
            }
            _ => {}
        }
        if self.eat(".") {
            name = format!("{name}.{}", self.word());
        }
        let mut args = Vec::new();
        if self.text[self.at..].starts_with('[') && !self.text[self.at..].starts_with("[]") {
            self.at += 1;
            while !self.eat("]") && self.at < self.text.len() {
                let before = self.at;
                args.push(self.union());
                self.eat(",");
                if self.at == before {
                    return Written::Unknown;
                }
            }
        }
        Written::Named(name, args)
    }

    /// `a, b int, c ...string)` or `int, string)`: one type per parameter.
    fn list(&mut self) -> Vec<Written> {
        let mut items: Vec<(Written, Option<Written>)> = Vec::new();
        while !self.eat(")") && self.at < self.text.len() {
            let before = self.at;
            let first = self.union();
            let rest = self.rest();
            let second = (!rest.is_empty() && !rest.starts_with([',', ')'])).then(|| self.union());
            items.push((first, second));
            self.eat(",");
            if self.at == before {
                self.at = self.text.len();
            }
        }
        if items.iter().all(|i| i.1.is_none()) {
            return items.into_iter().map(|i| i.0).collect();
        }
        let mut out = Vec::new();
        let mut last = Written::Unknown;
        for (_, ty) in items.into_iter().rev() {
            last = ty.unwrap_or(last);
            out.push(last.clone());
        }
        out.reverse();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{Written::*, *};

    fn n(name: &str, args: Vec<Written>) -> Written {
        Named(name.into(), args)
    }

    #[test]
    fn types() {
        let int = || n("int", vec![]);
        for (text, expected) in [
            ("[]*pkg.T", n("[]", vec![n("pkg.T", vec![])])),
            ("[len(x)]int", n("[]", vec![int()])),
            ("<-chan int", n("chan", vec![int()])),
            ("chan<- int", n("chan", vec![int()])),
            ("map[string]func(a, b int) (n int, err error)", n("map", vec![n("string", vec![]), Function(vec![int(), int()], Box::new(Tuple(vec![int(), n("error", vec![])])))])),
            ("func(int, ...string)", Function(vec![int(), n("string", vec![])], Box::new(Null))),
            ("Pair[int, []T]", n("Pair", vec![int(), n("[]", vec![n("T", vec![])])])),
            ("[]struct { a int; b string }", n("[]", vec![n("struct@2", vec![])])),
            ("interface{}", n("any", vec![])),
            ("*pkg.T `json:\"a\"`", n("pkg.T", vec![])),
            ("~int | ~string", Or(vec![int(), n("string", vec![])])),
        ] {
            assert_eq!(parse(text), expected, "{text}");
        }
        for text in ["", "(", "[", "map[", "func(", "chan", "a[", "é", "struct{", &"(".repeat(9000), &"func(".repeat(9000)] {
            parse(text);
        }
    }

    #[test]
    fn constraints_and_names() {
        assert!(built("a/b.go", "//go:build linux && !race\n\npackage b\n"));
        assert!(!built("a/b_windows_test.go", "package b\n"));
        assert!(!built("a/b.go", "//go:build ignore\npackage main\n"));
        assert!(constrained("a/b_linux.go", "package b\n"));
        assert!(constrained("a/b_windows_test.go", "package b\n"));
        assert!(constrained("a/b.go", "//go:build linux && amd64\n\npackage b\n"));
        assert!(!constrained("a/b.go", "package b\n"));
        assert!(!constrained("a/b_test.go", "package b\n"));
        assert!(package_names("gopkg.in.yaml.v3").contains(&"yaml".to_owned()));
        assert!(package_names("github.com.nats-io.nats.go").contains(&"nats".to_owned()));
        assert_eq!(package_names("github.com.mattn.go-sqlite3")[1], "sqlite3");
        assert_eq!(module_path("// x\nmodule example.com/a/b // c\n").as_deref(), Some("example.com.a.b"));
    }
}
