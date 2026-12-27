//! What differs between copies, as parameters.
use crate::lang::{facts, Facts};
use crate::project::{words, Project};
use crate::view::slice;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::BTreeMap;

/// Beyond this many values, one function for all is harder to read than its copies.
pub const MOST: usize = 3;

#[derive(Clone)]
struct Value {
    text: String,
    op: Op,
    ty: Option<String>,
}

/// Words that some language keeps for itself, among those code likes.
const KEYWORDS: &[&str] = &[
    "type", "class", "default", "func", "fn", "match", "from", "in", "import", "string", "case", "enum", "new", "delete", "package",
    "range", "map", "next", "end", "global", "function", "interface", "module", "use", "ref", "self", "this", "const", "static", "with",
    "is", "not", "and", "or", "if", "else", "for", "while", "return", "break", "continue", "int", "float", "double", "char", "bool",
    "long", "short", "object", "var", "let", "void", "union", "struct", "operator", "template", "namespace", "public", "private",
    "protected", "async", "await", "yield", "try", "catch", "throw", "finally", "do", "switch", "goto", "select", "go", "defer", "chan",
    "unsafe", "impl", "trait", "where", "mod", "move", "mut", "pub", "super", "crate", "dyn", "extern", "loop", "lambda", "pass", "raise",
    "def", "del", "elif", "except", "nonlocal", "assert", "none", "true", "false", "null", "nil", "begin", "ensure", "rescue", "then",
    "unless", "until", "when", "undef", "redo", "retry", "alias", "echo", "list", "print", "array", "abstract", "final", "base", "event",
    "fixed", "in", "internal", "lock", "out", "override", "params", "readonly", "sealed", "string", "virtual", "volatile", "arguments",
    "eval", "len", "id", "input", "format", "register", "signed", "unsigned", "auto", "inline", "typename", "using", "friend",
    "extends", "implements", "instanceof", "typeof", "export", "debugger", "enum", "sizeof", "typedef", "as", "by", "byte", "checked",
    "decimal", "delegate", "explicit", "foreach", "implicit", "stackalloc", "unchecked", "mutable", "nullptr", "constexpr", "decltype",
    "noexcept", "concept", "requires", "restrict", "asm", "box", "macro", "priv", "fallthrough", "defined",
];

pub struct Values<'a> {
    base: &'a Text,
    /// For each copy, what it has where the first has something else.
    copies: Vec<BTreeMap<NodeId, Value>>,
    /// Types of the values of the first, where one is asked for.
    types: BTreeMap<NodeId, Option<String>>,
}

pub struct Hole {
    pub name: String,
    pub places: Vec<NodeId>,
    /// One per copy, that of the first at 0.
    pub values: Vec<String>,
    /// The type of all the values, when it is known and the same.
    pub ty: Option<String>,
}

impl<'a> Values<'a> {
    pub fn new(base: &'a Text) -> Self {
        Self { base, copies: Vec::new(), types: BTreeMap::new() }
    }

    fn read(holes: &[(NodeId, NodeId)], other: &Text) -> BTreeMap<NodeId, Value> {
        let value = |y: NodeId| Value { text: given(other, y), op: other.tree.node(y).op, ty: None };
        holes.iter().map(|(x, y)| (*x, value(*y))).collect()
    }

    /// Would there still be few enough parameters?
    pub fn fits(&self, holes: &[(NodeId, NodeId)], other: &Text) -> bool {
        let mut all: Vec<_> = self.copies.iter().collect();
        let new = Self::read(holes, other);
        all.push(&new);
        self.group(&all).len() <= MOST
    }

    pub fn places(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.copies.iter().flat_map(|c| c.keys().copied())
    }

    pub fn add(&mut self, holes: Vec<(NodeId, NodeId)>, other: &Text) {
        self.copies.push(Self::read(&holes, other));
    }

    /// The types of what was added last: of the values of the first, then of those of the copy.
    pub fn typed(&mut self, holes: &[(NodeId, NodeId)], ours: impl Fn(NodeId) -> Option<String>, theirs: impl Fn(NodeId) -> Option<String>) {
        let Some(last) = self.copies.last_mut() else { return };
        for (x, y) in holes {
            self.types.entry(*x).or_insert_with(|| ours(*x));
            if let Some(v) = last.get_mut(x) {
                v.ty = theirs(*y);
            }
        }
    }

    /// Places that change together are one parameter.
    fn group(&self, copies: &[&BTreeMap<NodeId, Value>]) -> Vec<Hole> {
        let mut out: Vec<Hole> = Vec::new();
        let mut places: Vec<NodeId> = copies.iter().flat_map(|c| c.keys().copied()).collect();
        places.sort_unstable();
        places.dedup();
        for place in places {
            let own = Value {
                text: given(self.base, place),
                op: self.base.tree.node(place).op,
                ty: self.types.get(&place).cloned().flatten(),
            };
            let all: Vec<&Value> =
                std::iter::once(&own).chain(copies.iter().map(|c| c.get(&place).unwrap_or(&own))).collect();
            let values: Vec<String> = all.iter().map(|v| v.text.clone()).collect();
            // There a number has the type of what receives it.
            let received = match self.base.tree.lang {
                Lang::Go | Lang::Rust => matches!(own.op, Op::Int | Op::Float),
                // `1` and `1UL` are not of one type.
                lang => matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp),
            };
            let literal = (!received && all.iter().all(|v| v.op == own.op)).then(|| (facts(self.base.tree.lang).types)(own.op)).flatten();
            let ty = literal.map(str::to_owned).or_else(|| own.ty.clone().filter(|_| all.iter().all(|v| v.ty == own.ty)));
            let ty = one_of(self.base, &own, &values).or(ty);
            match out.iter_mut().find(|h| h.values == values) {
                Some(hole) => hole.places.push(place),
                None => out.push(Hole { name: String::new(), places: vec![place], values, ty }),
            }
        }
        out
    }

    /// `taken`: names the parameters must not have.
    pub fn parameters(&self, project: &Project, taken: &[String]) -> Result<Vec<Hole>, String> {
        let mut out = self.group(&self.copies.iter().collect::<Vec<_>>());
        let mut taken: Vec<String> = taken.to_vec();
        for hole in &mut out {
            let classes = hole.values.iter().all(|v| v.ends_with("::class"));
            let wanted = shared(&hole.values).unwrap_or_else(|| if classes { "class".into() } else { self.called(project, hole.places[0]) });
            // `$class` is a name like another.
            let kept = |n: &String| self.base.tree.lang != Lang::Php && KEYWORDS.contains(&n.as_str());
            let free = |n: &String| !taken.contains(n) && !kept(n);
            let name = std::iter::once(wanted.clone())
                .chain((2..9).map(|i| format!("{wanted}{i}")))
                .map(|n| styled(&n, self.base))
                .find(free)
                .ok_or("no name is free for a parameter")?;
            taken.push(name.clone());
            hole.name = name;
        }
        Ok(out)
    }

    /// The name of the parameter a function of the project gives to this argument.
    fn received(&self, project: &Project, call: NodeId, place: NodeId) -> Option<String> {
        let tree = &self.base.tree;
        let callee = tree.name(tree.child(call, Role::Callee)?);
        if ["assert", "expect", "to", "Equal", "eq", "refute"].iter().any(|p| callee.starts_with(p)) {
            return Some("expected".into());
        }
        let i = tree.with_role(call, Role::Arg).position(|a| a == place)?;
        let mut names = project.named(callee).filter(|(u, _)| u.lang == tree.lang).filter_map(|(_, f)| f.params.get(i + crate::types::shift(tree.lang, f))).map(|p| &*p.name);
        let first = names.next()?;
        names.all(|n| n == first).then(|| first.to_owned())
    }

    /// What the code around a value calls it.
    fn called(&self, project: &Project, place: NodeId) -> String {
        let (tree, parents) = (&self.base.tree, &self.base.parents);
        let above = parents[place as usize];
        let role = tree.node(place).role;
        let of = |r| tree.child(above, r).map(|n| tree.name(n).to_owned());
        let found = if above == NONE {
            None
        } else {
            match tree.node(above).kind {
                Kind::NamedArg | Kind::Entry => Some(tree.name(above).to_owned()).filter(|n| !n.is_empty()).or_else(|| of(Role::Key)),
                Kind::Let | Kind::Assign => of(Role::Target),
                Kind::Binary => of(if role == Role::Left { Role::Right } else { Role::Left }),
                Kind::Index => Some("key".into()),
                Kind::Call if role == Role::Arg => self.received(project, above, place),
                Kind::Call if role == Role::Callee => Some(if tree.node(place).kind == Kind::Name { "make" } else { "call" }.into()),
                _ => None,
            }
        };
        let word = |s: &str| {
            let s = s.trim_matches(|c: char| !c.is_alphanumeric());
            let fine = s.len() > 1 && s.len() < 24 && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
            (fine && !s.starts_with(|c: char| c.is_numeric())).then(|| s.replace('-', "_"))
        };
        found.as_deref().and_then(word).unwrap_or_else(|| {
            match (tree.node(place).kind, tree.node(place).op) {
                (Kind::Literal, Op::Str) => "text",
                (Kind::Literal, Op::Int | Op::Float) => "number",
                (Kind::Literal, Op::Bool) => "enabled",
                _ => "value",
            }
            .into()
        })
    }
}

/// `'poll' | 'native'`: TypeScript may only accept these words there, not any string.
fn one_of(text: &Text, own: &Value, values: &[String]) -> Option<String> {
    let word = |v: &String| {
        let inner = v.strip_prefix(['\'', '"']).and_then(|v| v.strip_suffix(['\'', '"']));
        inner.is_some_and(|v| (1..24).contains(&v.len()) && v.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'))
    };
    if text.tree.lang != Lang::TypeScript || own.op != Op::Str || !values.iter().all(word) {
        return None;
    }
    let mut each: Vec<&str> = values.iter().map(String::as_str).collect();
    each.sort_unstable();
    each.dedup();
    Some(each.join(" | "))
}

/// The value as an argument: a class of PHP is given by its name.
fn given(text: &Text, node: NodeId) -> String {
    let written = slice(text, node);
    // `Variable`, `Node\\Expr\\Variable`; `MAX_SIZE` is a constant.
    let last = written.rsplit('\\').next().unwrap_or(written);
    let class = text.tree.lang == Lang::Php
        && written.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '\\')
        && last.starts_with(char::is_uppercase) && last.contains(char::is_lowercase);
    if class { format!("{written}::class") } else { written.to_owned() }
}

/// `FILTER_FLAG_IPV4`, `FILTER_FLAG_IPV6`: a `filter_flag`.
fn shared(values: &[String]) -> Option<String> {
    let named = |v: &String| v.chars().all(|c| c.is_alphanumeric() || "_.:\\$>-".contains(c)) && v.starts_with(|c: char| !c.is_numeric() && c != '-');
    if !values.iter().all(named) {
        return None;
    }
    let parts: Vec<Vec<String>> = values.iter().map(|v| {
        let last = v.rsplit(['.', ':', '\\', '>']).next().unwrap_or(v);
        crate::extract::parts(last)
    }).collect();
    let first = &parts[0];
    let same = first.iter().enumerate().take_while(|(i, w)| parts.iter().all(|p| p.get(*i) == Some(w))).count();
    let words = &first[..same];
    (words.iter().map(String::len).sum::<usize>() > 3 && parts.iter().all(|p| p.len() > same)).then(|| words.join("_"))
}

/// `max_size` or `maxSize`, as the language has it, or the file where both are
/// usual.
pub fn styled(name: &str, text: &Text) -> String {
    let snake = match text.tree.lang {
        Lang::Python | Lang::Ruby | Lang::Rust => true,
        Lang::C | Lang::Cpp | Lang::Php => {
            let mut more = 0;
            for w in words(&text.source).filter(|w| w.starts_with(char::is_lowercase)) {
                more += i32::from(w.contains('_')) - i32::from(!w.contains('_') && w.contains(char::is_uppercase));
            }
            more >= 0
        }
        _ => false,
    };
    let mut out = String::new();
    let mut up = false;
    for (i, c) in name.chars().enumerate() {
        match c {
            '_' if !snake => up = i > 0,
            _ if snake && c.is_uppercase() => {
                if i > 0 && !out.ends_with('_') && !name.chars().nth(i - 1).is_some_and(char::is_uppercase) {
                    out.push('_');
                }
                out.extend(c.to_lowercase());
            }
            _ if up => {
                out.extend(c.to_uppercase());
                up = false;
            }
            _ if i == 0 => out.extend(c.to_lowercase()),
            _ => out.push(c),
        }
    }
    out
}

impl Hole {
    /// The declaration of the parameter, without its default.
    pub fn written(&self, facts: &Facts) -> Result<String, String> {
        if !facts.typed {
            return Ok(self.reference(facts));
        }
        let ty = self.ty.as_deref().ok_or("the type of a value that differs is not known")?;
        Ok(crate::extract::declared(facts, &self.name, ty))
    }

    /// What is written instead of the value: `{ dir }` is `{ dir: dir2 }`, or the key would change.
    pub fn at(&self, text: &Text, place: NodeId, facts: &Facts) -> String {
        let (tree, above) = (&text.tree, text.parents[place as usize]);
        let (n, new) = (tree.node(place), self.reference(facts));
        let short = above != NONE && {
            let up = tree.node(above);
            up.kind == Kind::Entry && (up.start, up.end) == (n.start, n.end)
        };
        if short { format!("{}: {new}", tree.name(above)) } else { new }
    }

    pub fn reference(&self, facts: &Facts) -> String {
        if facts.this == "$this->" {
            format!("${}", self.name)
        } else {
            self.name.clone()
        }
    }
}
