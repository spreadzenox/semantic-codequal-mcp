//! What differs between copies, as parameters.
use crate::lang::{facts, Facts};
use crate::project::{words, Project};
use crate::view::{line_start, slice};
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::BTreeMap;

/// Beyond this many values, one function for all is harder to read than its copies.
pub const MOST: usize = 2;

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
    "noexcept", "concept", "requires", "restrict", "asm", "box", "macro", "priv", "fallthrough", "defined", "extension", "protocol", "guard",
    "repeat", "init", "subscript", "inout", "throws", "rethrows",
];

/// Is the word one that some language keeps?
pub fn kept(name: &str) -> bool {
    KEYWORDS.contains(&name)
}

/// Is the word one that this language keeps, so that no function can have it for a name?
pub fn reserved(lang: Lang, name: &str) -> bool {
    let c = "auto break case char const continue default do double else enum extern float for goto if inline int long register restrict return short signed \
        sizeof static struct switch typedef union unsigned void volatile while bool true false";
    let words = match lang {
        Lang::Python => "False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda \
            nonlocal not or pass raise return try while with yield",
        Lang::JavaScript | Lang::TypeScript => "arguments await break case catch class const continue debugger default delete do else enum eval export extends false \
            finally for function if implements import in instanceof interface let new null package private protected public return static super switch this throw \
            true try typeof var void while with yield",
        Lang::Rust => "Self abstract as async await become box break const continue crate do dyn else enum extern false final fn for gen if impl in let loop macro \
            match mod move mut override priv pub ref return self static struct super trait true try type typeof unsafe unsized use virtual where while yield",
        Lang::Go => "break case chan const continue default defer else fallthrough for func go goto if import init interface map package range return select struct \
            switch type var",
        Lang::Ruby => "BEGIN END alias and begin break case class def do else elsif end ensure false for if in module next nil not or redo rescue retry return self \
            super then true undef unless until when while yield",
        Lang::Php => "abstract and array as break callable case catch class clone const continue declare default die do echo else elseif empty enddeclare endfor \
            endforeach endif endswitch endwhile eval exit extends final finally fn for foreach function global goto if implements include include_once instanceof \
            insteadof interface isset list match namespace new or print private protected public readonly require require_once return static switch throw trait try \
            unset use var while xor yield",
        Lang::Java => "_ abstract assert boolean break byte case catch char class const continue default do double else enum extends false final finally float for goto \
            if implements import instanceof int interface long native new null package private protected public return short static strictfp super switch \
            synchronized this throw throws transient true try void volatile while",
        Lang::CSharp => "abstract as base bool break byte case catch char checked class const continue decimal default delegate do double else enum event explicit \
            extern false finally fixed float for foreach goto if implicit in int interface internal is lock long namespace new null object operator out override \
            params private protected public readonly ref return sbyte sealed short sizeof stackalloc static string struct switch this throw true try typeof uint \
            ulong unchecked unsafe ushort using virtual void volatile while",
        Lang::Kotlin => "as break class continue do else false for fun if in interface is null object package return super this throw true try typealias typeof val var \
            when while",
        Lang::Swift => "Any Self as associatedtype break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate for func \
            guard if import in init inout internal is let nil operator precedencegroup private protocol public repeat rethrows return self static struct subscript \
            super switch throw throws true try typealias var where while",
        Lang::C => c,
        Lang::Cpp => {
            let more = "alignas alignof and asm catch class co_await co_return co_yield concept consteval constexpr constinit const_cast decltype delete \
                dynamic_cast explicit export friend mutable namespace new noexcept not nullptr operator or private protected public reinterpret_cast requires \
                static_assert static_cast template this thread_local throw try typeid typename using virtual wchar_t xor";
            return c.split_whitespace().chain(more.split_whitespace()).any(|w| w == name);
        }
    };
    words.split_whitespace().any(|w| w == name || lang == Lang::Php && w.eq_ignore_ascii_case(name))
}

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
    /// Nothing around the value says what it is: `text`, `number`.
    pub vague: bool,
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
        // `UInt8(ascii: "a")`: a type decides what is written there.
        let builds = |p: NodeId| {
            let tree = &self.base.tree;
            let up = |n: NodeId| self.base.parents[n as usize];
            let call = if up(p) != NONE && tree.node(up(p)).kind == Kind::NamedArg { up(up(p)) } else { up(p) };
            tree.node(p).kind == Kind::Literal && call != NONE && tree.node(call).kind == Kind::Call && tree.child(call, Role::Callee).is_some_and(|c| tree.name(c).starts_with(char::is_uppercase))
        };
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
                lang => matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift),
            };
            let literal = (!received && all.iter().all(|v| v.op == own.op)).then(|| (facts(self.base.tree.lang).types)(own.op)).flatten();
            let ty = literal.map(str::to_owned).or_else(|| own.ty.clone().filter(|_| all.iter().all(|v| v.ty == own.ty)));
            let ty = one_of(self.base, &own, &values).or(ty);
            // `1` is an `Int` here, a `Double` there; `"a"` a `String`, then a `Unicode.Scalar`.
            match out.iter_mut().find(|h| h.values == values && (h.ty == ty || self.base.tree.lang != Lang::Swift || !matches!(own.op, Op::Int | Op::Float) && !h.places.iter().any(|p| builds(*p)) && !builds(place))) {
                Some(hole) => hole.places.push(place),
                None => out.push(Hole { name: String::new(), places: vec![place], values, ty, vague: false }),
            }
        }
        out
    }

    /// `taken`: names the parameters must not have.
    pub fn parameters(&self, project: &Project, taken: &[String]) -> Result<Vec<Hole>, String> {
        let mut out = self.group(&self.copies.iter().collect::<Vec<_>>());
        let mut taken: Vec<String> = taken.to_vec();
        // As an argument it would be harder to read than where it is.
        if out.iter().any(|h| h.values.iter().any(|v| v.contains('\n'))) {
            return Err("what differs takes several lines".into());
        }
        let (text, lang) = (self.base, self.base.tree.lang);
        if lang == Lang::Rust && self.places().any(|p| formats(text, p)) {
            return Err("what differs is the text a macro is written with".into());
        }
        if self.places().any(|p| compiled(text, p)) {
            return Err("what differs is the value of a constant, that no parameter can give".into());
        }
        if self.places().any(|p| crate::moved::lasting(text, p)) {
            return Err("what differs fills a `static`, once for all who call it".into());
        }
        if self.places().any(|p| macro_static(project, text, p)) {
            return Err("what differs is given to a macro that keeps a `static` of its own".into());
        }
        if lang == Lang::CSharp && self.places().any(|p| nameof(text, p)) {
            return Err("what differs is the name an exception gives".into());
        }
        if matches!(lang, Lang::C | Lang::Cpp) && self.places().any(|p| between_texts(text, p)) {
            return Err("what differs stands between two texts".into());
        }
        if self.places().any(|p| pasted_macro(project, text, p)) {
            return Err("a macro joins what differs to a word".into());
        }
        if self.places().any(|p| matched(text, p)) {
            return Err("what differs is what a value is matched with, that no parameter can give".into());
        }
        for hole in &mut out {
            // `chain(20)` and `c[..=20]`: the number is a `u32`, then a `usize`.
            let of: Vec<&String> = hole.places.iter().filter_map(|p| self.types.get(p)?.as_ref()).collect();
            if matches!(lang, Lang::Go | Lang::Rust) && of.iter().any(|t| *t != of[0]) {
                return Err("what differs is of two types".into());
            }
            if hole.ty.as_deref() == Some("int") && hole.places.iter().any(|p| narrow(project, text, *p)) {
                return Err("what differs is a number that is no `int`".into());
            }
            if lang == Lang::Rust && hole.ty.as_deref() == Some("&str") && hole.values.iter().all(|v| v.starts_with(['"', 'r'])) && hole.places.iter().any(|p| outlives(project, text, *p)) {
                hole.ty = Some("&'static str".into());
            }
        }
        for hole in out.iter_mut().filter(|h| lang == Lang::TypeScript && h.ty.as_deref() == Some("string")) {
            // `t(key: MessageKey)`: not any text.
            let Some(ty) = hole.places.iter().find_map(|p| accepted(project, text, *p)).filter(|t| t != "string") else { continue };
            if !words(&ty).all(|w| words(&text.source).any(|k| k == w)) {
                return Err(format!("what differs must be a `{ty}`, that its file does not name"));
            }
            hole.ty = Some(ty);
        }
        for hole in &mut out {
            if let Some(name) = self.made_from(hole).filter(|_| hole.places.len() == 1) {
                (hole.name, hole.vague) = (name, false);
                continue;
            }
            let classes = hole.values.iter().all(|v| v.ends_with("::class"));
            let known = shared(&hole.values).or_else(|| classes.then(|| "class".into()));
            let (wanted, vague) = match known.or_else(|| hole.places.iter().find_map(|p| self.called(project, *p))) {
                Some(name) => (name, false),
                None => (self.kind(hole.places[0]).to_owned(), true),
            };
            // `let i = 1` in the head of a loop: where it starts.
            let above = self.base.parents[hole.places[0] as usize];
            // Two functions with a word in common: what it does is not said.
            let vague = vague || self.base.tree.node(hole.places[0]).role == Role::Callee && !hole.values.iter().all(|v| *v == hole.values[0]);
            let starts = above != NONE && self.base.tree.node(above).role == Role::Init;
            // `$class` is a name like another.
            let kept = |n: &String| self.base.tree.lang != Lang::Php && KEYWORDS.contains(&n.as_str());
            let free = |n: &String| !taken.contains(n) && !kept(n);
            let name = std::iter::once(wanted.clone())
                .chain(starts.then(|| format!("first_{wanted}")))
                .chain((2..9).map(|i| format!("{wanted}{i}")))
                .map(|n| styled(&n, self.base))
                .find(free)
                .ok_or("no name is free for a parameter")?;
            taken.push(name.clone());
            hole.vague = vague || name.ends_with(|c: char| c.is_ascii_digit()) && !wanted.ends_with(|c: char| c.is_ascii_digit());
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
        if tree.node(place).op == Op::Str && ["Error", "Exception", "Failure", "Warning"].iter().any(|e| callee.ends_with(e)) {
            return Some("message".into());
        }
        if let Some((_, _, name)) = RECEIVED.iter().find(|(c, k, _)| *c == callee && *k == i) {
            return Some((*name).into());
        }
        // The one of the same file is the one it calls.
        let here = project.named(callee).find(|(u, f)| *u.path == *self.base.path && f.params.len() > i);
        if let Some((_, f)) = here {
            return f.params.get(i + crate::types::shift(tree.lang, f)).map(|p| p.name.to_string()).filter(|n| !n.is_empty());
        }
        let mut names = project.named(callee).filter(|(u, _)| u.lang == tree.lang).filter_map(|(_, f)| f.params.get(i + crate::types::shift(tree.lang, f))).map(|p| &*p.name);
        let first = names.next()?;
        names.all(|n| n == first).then(|| first.to_owned())
    }

    /// `let path = Path::new("a")`: in Rust, `path` can be made from `path`.
    fn made_from(&self, hole: &Hole) -> Option<String> {
        let (tree, parents) = (&self.base.tree, &self.base.parents);
        let place = hole.places[0];
        let (call, set) = (parents[place as usize], parents[parents[place as usize] as usize]);
        let made = tree.lang == Lang::Rust && tree.node(place).role == Role::Arg && tree.node(call).role == Role::Value && tree.node(set).kind == Kind::Let && tree.with_role(call, Role::Arg).count() == 1;
        let target = tree.child(set, Role::Target).filter(|t| made && tree.node(*t).kind == Kind::Name)?;
        let mut around = set;
        while tree.node(around).kind != Kind::Function && parents[around as usize] != NONE {
            around = parents[around as usize];
        }
        // The first time that the function around says it.
        let first = tree.subtree(around).find(|id| matches!(tree.node(*id).kind, Kind::Name | Kind::Param) && tree.name(*id) == tree.name(target));
        (first == Some(target)).then(|| tree.name(target).to_owned())
    }

    /// What the code around a value calls it.
    fn called(&self, project: &Project, place: NodeId) -> Option<String> {
        let (tree, parents) = (&self.base.tree, &self.base.parents);
        let mut place = place;
        let mut above = parents[place as usize];
        // `new Error(json.error || 'refused')`: what the whole is.
        while above != NONE && tree.node(above).kind == Kind::Binary && matches!(tree.node(above).op, Op::Or | Op::Nullish) {
            (place, above) = (above, parents[above as usize]);
        }
        if above == NONE {
            return None;
        }
        let role = tree.node(place).role;
        let of = |r| tree.child(above, r).map(|n| tree.name(n).to_owned());
        let pattern = tree.node(place).op == Op::Regex || tree.node(above).kind == Kind::Member && role == Role::Object && matches!(tree.name(above), "test" | "exec" | "match" | "search" | "fullmatch" | "finditer");
        let found = match tree.node(above).kind {
            _ if pattern => Some("pattern".into()),
            Kind::NamedArg | Kind::Entry => Some(tree.name(above).to_owned()).filter(|n| !n.is_empty()).or_else(|| of(Role::Key)),
            Kind::Let | Kind::Assign => of(Role::Target),
            Kind::Binary => of(if role == Role::Left { Role::Right } else { Role::Left }),
            Kind::Index => Some("key".into()),
            Kind::Call if role == Role::Arg && tree.node(place).kind == Kind::Binary => {
                let callee = tree.child(above, Role::Callee).map_or("", |c| tree.name(c));
                ["Error", "Exception"].iter().any(|e| callee.ends_with(e)).then(|| "message".into())
            }
            Kind::Call if role == Role::Arg => self.received(project, above, place),
            _ => None,
        };
        let word = |s: &str| {
            let s = s.trim_matches(|c: char| !c.is_alphanumeric());
            let fine = s.len() > 1 && s.len() < 24 && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
            (fine && !s.starts_with(|c: char| c.is_numeric())).then(|| s.replace('-', "_"))
        };
        found.as_deref().and_then(word)
    }

    /// Nothing says more of it than its type.
    fn kind(&self, place: NodeId) -> &'static str {
        let tree = &self.base.tree;
        match (tree.node(place).kind, tree.node(place).op) {
            _ if tree.node(place).role == Role::Callee => if tree.node(place).kind == Kind::Name { "make" } else { "call" },
            (Kind::Literal, Op::Str) => "text",
            (Kind::Literal, Op::Int | Op::Float) => "number",
            (Kind::Literal, Op::Bool) => "enabled",
            _ => "value",
        }
    }
}

/// What the usual functions of the languages call what they are given.
const RECEIVED: &[(&str, usize, &str)] = &[
    ("getItem", 0, "key"), ("setItem", 0, "key"), ("removeItem", 0, "key"), ("get", 0, "key"), ("fetch", 0, "url"), ("urlopen", 0, "url"),
    ("getElementById", 0, "element_id"), ("querySelector", 0, "selector"), ("querySelectorAll", 0, "selector"), ("createElement", 0, "tag"),
    ("addEventListener", 0, "event_name"), ("CustomEvent", 0, "event_name"), ("execute", 0, "query"), ("open", 0, "path"), ("Path", 0, "path"),
    ("getattr", 1, "field"), ("setattr", 1, "field"), ("log", 0, "message"), ("print", 0, "message"), ("warn", 0, "message"), ("info", 0, "message"),
    ("add_argument", 0, "flag"), ("RegExp", 0, "pattern"), ("getContext", 0, "kind"), ("setTimeout", 1, "delay_ms"), ("sleep", 0, "seconds"),
];

/// TypeScript: what the function that is called says of this argument.
fn accepted(project: &Project, text: &Text, place: NodeId) -> Option<String> {
    let (tree, call) = (&text.tree, text.parents[place as usize]);
    let callee = tree.child(call, Role::Callee).filter(|c| tree.node(call).kind == Kind::Call && tree.node(*c).kind == Kind::Name)?;
    let i = tree.with_role(call, Role::Arg).position(|a| a == place)?;
    let (mut path, mut name) = (text.path.clone(), tree.name(callee).to_owned());
    // A file may give what it takes from another.
    for _ in 0..4 {
        let there = project.text(&path);
        let there = there.as_ref().as_ref()?;
        let own = there.tree.tops().into_iter().flat_map(|c| there.tree.subtree(c).take(4)).find(|f| there.tree.node(*f).kind == Kind::Function && there.tree.name(*f) == name);
        if let Some(f) = own {
            let ty = there.tree.with_role(f, Role::Param).nth(i).and_then(|p| there.tree.child(p, Role::Type))?;
            return Some(slice(there, ty).trim_start_matches(':').trim().to_owned());
        }
        match project.meaning(&path, &name) {
            crate::project::Meaning::Of(file, what) if file != path => (path, name) = (file, what),
            _ => return None,
        }
    }
    None
}

/// Rust: `"{} left"` in `println!("{} left", n)`, that no parameter can be.
fn formats(text: &Text, place: NodeId) -> bool {
    let (tree, call) = (&text.tree, text.parents[place as usize]);
    let said = |n: NodeId| tree.node(n).op == Op::Str || tree.node(n).kind == Kind::Template;
    if said(place) && tree.node(call).kind == Kind::Assert {
        return tree.child(call, Role::Value) == Some(place);
    }
    if !said(place) || tree.node(call).kind != Kind::Call || !tree.node(call).is(flag::MACRO) {
        return false;
    }
    let args: Vec<NodeId> = tree.with_role(call, Role::Arg).collect();
    let name = tree.child(call, Role::Callee).map_or("", |c| tree.name(c)).trim_end_matches('!').rsplit(':').next().unwrap_or("");
    !matches!(name, "vec" | "dbg" | "json" | "assert_matches") && args.into_iter().find(|a| said(*a)) == Some(place)
}

/// `const query = "…"` where the compiler wants to know it: it can be no parameter.
fn compiled(text: &Text, place: NodeId) -> bool {
    let word = match text.tree.lang {
        Lang::Go | Lang::Rust | Lang::CSharp | Lang::Kotlin => "const",
        Lang::Cpp | Lang::C => "constexpr",
        _ => return false,
    };
    // `static const int level = read("LEVEL");`: read once, with what the first call gives.
    let once = |head: &str| matches!(text.tree.lang, Lang::Rust | Lang::C | Lang::Cpp) && head.trim_start().starts_with("static ");
    let node = |n: NodeId| text.tree.node(n);
    std::iter::successors(Some(place), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE))
        // `static WORD: LazyLock<Regex> = LazyLock::new(|| …)`: a function written there is in it.
        .take_while(|n| node(*n).kind != Kind::Function || node(*n).is(flag::LAMBDA))
        .filter(|n| node(*n).kind == Kind::Let)
        .map(|n| &text.source[line_start(&text.source, node(n).start as usize)..node(place).start as usize])
        .any(|head| once(head) || words(head.split('=').next().unwrap_or("")).any(|w| w == word))
}

/// `Some("paid") => …`, `case "paid":`, `x is "paid"`: with a parameter there, it would name what comes,
/// whatever it is, or be refused.
fn matched(text: &Text, place: NodeId) -> bool {
    let (tree, lang) = (&text.tree, text.tree.lang);
    if !matches!(lang, Lang::Rust | Lang::Python | Lang::Ruby | Lang::CSharp | Lang::Java | Lang::C | Lang::Cpp) {
        return false;
    }
    let node = |n: NodeId| tree.node(n);
    std::iter::successors(Some(place), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE)).take_while(|n| node(*n).kind != Kind::Function).any(|n| {
        let up = text.parents[n as usize];
        if up == NONE {
            return false;
        }
        let case = || text.source[node(up).start as usize..].starts_with("in ");
        match node(up).kind {
            // `when "paid"` of Ruby compares.
            Kind::Case => node(n).role == Role::Pattern && (lang != Lang::Ruby || case()),
            Kind::Binary => lang == Lang::CSharp && node(n).role == Role::Right && matches!(node(up).op, Op::Is | Op::IsNot | Op::InstanceOf),
            Kind::Let | Kind::Loop => lang == Lang::Rust && node(n).role == Role::Target,
            Kind::Call => lang == Lang::Rust && node(up).is(flag::MACRO) && node(n).role != Role::Callee
                && tree.child(up, Role::Callee).is_some_and(|c| matches!(tree.name(c).trim_end_matches('!'), "matches" | "assert_matches"))
                && tree.child(up, Role::Arg) != Some(n),
            _ => false,
        }
    })
}

/// `new byte[]{10}`, `short size = 3;`: a number of Java or C# that an `int` is not taken for.
fn narrow(project: &Project, text: &Text, place: NodeId) -> bool {
    const NO_INT: [&str; 14] = ["byte", "short", "char", "sbyte", "ushort", "uint", "ulong", "nuint", "Byte", "Short", "Character", "Long", "Double", "Float"];
    let (tree, lang) = (&text.tree, text.tree.lang);
    if !matches!(lang, Lang::Java | Lang::CSharp) {
        return false;
    }
    let no_int = |ty: &str| NO_INT.contains(&ty.trim().trim_start_matches(':').trim().trim_end_matches(['?', '[', ']', ' ']));
    let typed = |id: NodeId| tree.child(id, Role::Type).is_some_and(|t| no_int(slice(text, t)));
    let mut at = place;
    while text.parents[at as usize] != NONE {
        let (from, up) = (at, text.parents[at as usize]);
        at = up;
        let made = slice(text, up).strip_prefix("new ").and_then(|s| s.split(['(', '{']).next()).is_some_and(|ty| ty.contains('[') && no_int(ty));
        match tree.node(up).kind {
            _ if made => return true,
            Kind::Let => return typed(up),
            Kind::Assign => {
                let function = std::iter::successors(Some(up), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE)).find(|n| tree.node(*n).kind == Kind::Function);
                return function.zip(tree.child(up, Role::Target)).and_then(|(f, t)| project.value(text, &[f], t, 4)).is_some_and(|t| no_int(&t));
            }
            Kind::Call => {
                let Some(i) = tree.with_role(up, Role::Arg).position(|a| a == from) else { return false };
                let name = tree.child(up, Role::Callee).map_or("", |c| tree.name(c));
                return project.named(name).filter(|(u, _)| u.lang == lang).any(|(u, f)| {
                    project.text(&u.path).as_ref().as_ref().is_some_and(|t| t.tree.with_role(f.node, Role::Param).nth(i).and_then(|p| t.tree.child(p, Role::Type)).is_some_and(|ty| no_int(slice(t, ty))))
                });
            }
            Kind::Return | Kind::Function | Kind::Block => {
                let function = std::iter::successors(Some(up), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE)).find(|n| tree.node(*n).kind == Kind::Function);
                return tree.node(up).kind == Kind::Return && function.is_some_and(typed);
            }
            _ => {}
        }
    }
    false
}

/// Rust: may what receives this text keep it, so that it must be there until the end?
fn outlives(project: &Project, text: &Text, place: NodeId) -> bool {
    const READ: [&str; 34] = [
        "expect", "expect_err", "unwrap_or", "contains", "starts_with", "ends_with", "push_str", "join", "split", "rsplit", "split_once", "find", "rfind", "replace", "strip_prefix",
        "strip_suffix", "trim_start_matches", "trim_end_matches", "eq", "cmp", "get", "remove", "contains_key", "from", "to_string", "to_owned", "into", "insert_str", "parse",
        "from_str", "set_var", "var", "env", "arg",
    ];
    let (tree, call) = (&text.tree, text.parents[place as usize]);
    let n = tree.node(call);
    match n.kind {
        Kind::Binary | Kind::Index | Kind::Assert | Kind::Member => false,
        Kind::Call if n.is(flag::MACRO) || tree.node(place).role != Role::Arg => false,
        Kind::Call => {
            let Some(callee) = tree.child(call, Role::Callee) else { return true };
            let whole = slice(text, callee);
            let name = tree.name(callee).rsplit("::").next().unwrap_or("");
            let made = ["Path::new", "Command::new", "Regex::new", "OsStr::new", "CString::new"].iter().any(|m| whole.ends_with(m));
            if made || READ.contains(&name) {
                return false;
            }
            let i = tree.with_role(call, Role::Arg).position(|a| a == place).unwrap_or(0);
            let mut all = project.named(name).filter(|(u, _)| u.lang == Lang::Rust).peekable();
            // A function of the project says it itself.
            all.peek().is_none() || !all.all(|(u, f)| project.text(&u.path).as_ref().as_ref().is_some_and(|t| {
                let own = t.tree.child(f.node, Role::Param).is_some_and(|p| t.tree.name(p) == "self");
                let ty = t.tree.with_role(f.node, Role::Param).nth(i + usize::from(own)).and_then(|p| t.tree.child(p, Role::Type)).map(|t2| slice(t, t2));
                ty.is_some_and(|ty| ty.trim_start_matches(':').trim() == "&str" || ty.contains("AsRef<") || ty.contains("impl Into<String>"))
            }))
        }
        _ => true,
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
    if parts.iter().all(|p| p == first) && values.iter().all(|v| v == &values[0]) {
        return Some(first.join("_"));
    }
    if words.iter().map(String::len).sum::<usize>() > 3 && parts.iter().all(|p| p.len() > same) {
        return Some(words.join("_"));
    }
    // `MAX_BYTES`, `IMAGE_MAX_BYTES`: a `max_bytes`.
    let end = first.iter().rev().enumerate().take_while(|(i, w)| parts.iter().all(|p| p.iter().rev().nth(*i) == Some(w))).count();
    let words = &first[first.len() - end..];
    (words.iter().map(String::len).sum::<usize>() > 2).then(|| words.join("_"))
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

/// Why a parameter cannot be written.
pub const UNKNOWN: &str = "the type of a value that differs is not known";

impl Hole {
    /// The declaration of the parameter, without its default.
    pub fn written(&self, facts: &Facts) -> Result<String, String> {
        if !facts.typed {
            return Ok(self.reference(facts));
        }
        let ty = self.ty.as_deref().ok_or(UNKNOWN)?;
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

/// Given to a macro of the project that keeps a `static` of its own: `REAL("cuCtxDetach", …)`.
fn macro_static(project: &Project, text: &Text, place: NodeId) -> bool {
    let tree = &text.tree;
    let mut at = place;
    while at != NONE && tree.node(at).kind != Kind::Function {
        let up = text.parents[at as usize];
        if up == NONE {
            break;
        }
        if tree.node(up).kind == Kind::Call && tree.node(at).role != Role::Callee {
            let name = tree.child(up, Role::Callee).map_or("", |c| tree.name(c)).trim_end_matches('!').rsplit(':').next().unwrap_or("");
            if crate::moved::macro_holds_static(project, name) {
                return true;
            }
        }
        at = up;
    }
    false
}

/// C#: `nameof(email)` — what differs is a name only that call can give.
fn nameof(text: &Text, place: NodeId) -> bool {
    let tree = &text.tree;
    let mut at = place;
    while at != NONE && tree.node(at).kind != Kind::Function {
        let up = text.parents[at as usize];
        if up != NONE && tree.node(up).kind == Kind::Call && tree.child(up, Role::Callee).is_some_and(|c| tree.name(c) == "nameof") {
            return tree.node(at).role != Role::Callee;
        }
        at = up;
    }
    false
}

/// Given to a macro that joins its argument to a word or a text: `SHADER_SPV("mm-naive")`.
fn pasted_macro(project: &Project, text: &Text, place: NodeId) -> bool {
    let tree = &text.tree;
    let mut at = place;
    while at != NONE && tree.node(at).kind != Kind::Function {
        let up = text.parents[at as usize];
        if up == NONE {
            break;
        }
        if tree.node(up).kind == Kind::Call && tree.node(at).role != Role::Callee {
            let name = tree.child(up, Role::Callee).map_or("", |c| tree.name(c)).trim_end_matches('!').rsplit(':').next().unwrap_or("");
            let index = tree.children(up).into_iter().filter(|c| tree.node(*c).role == Role::Arg).position(|c| c == at);
            if let Some(k) = index {
                if crate::extract::pasted(project, name, k, 4) {
                    return true;
                }
            }
        }
        at = up;
    }
    false
}

/// `"a" NAME "b"` is one text: with a parameter there, the literals would not join.
fn between_texts(text: &Text, place: NodeId) -> bool {
    let n = text.tree.node(place);
    text.source[..n.start as usize].trim_end().ends_with('"') && text.source[n.end as usize..].trim_start().starts_with('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_kept_by_its_own_languages_only() {
        for (name, free, taken) in [("go", Lang::Python, Lang::Go), ("move", Lang::Python, Lang::Rust), ("match", Lang::Python, Lang::Rust), ("type", Lang::TypeScript, Lang::Go), ("next", Lang::Go, Lang::Ruby), ("List", Lang::Java, Lang::Php), ("delete", Lang::C, Lang::Cpp)] {
            assert!(!reserved(free, name) && reserved(taken, name), "{name}");
        }
    }
}
