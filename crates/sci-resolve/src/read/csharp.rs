//! What only C# asks of the reader: types spelled with their arity, names
//! looked up from a class rather than from a function, and expressions whose
//! type comes from where they stand (`new()`, `out var x`, a lambda).
use super::Reader;
use crate::unit::*;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};
use std::sync::Arc;

/// Classes behind the words of the language.
pub(crate) fn keyword(word: &str) -> Option<&'static str> {
    Some(match word {
        "string" => "String",
        "object" => "Object",
        "int" => "Int32",
        "uint" => "UInt32",
        "long" => "Int64",
        "ulong" => "UInt64",
        "short" => "Int16",
        "ushort" => "UInt16",
        "byte" => "Byte",
        "sbyte" => "SByte",
        "bool" => "Boolean",
        "char" => "Char",
        "float" => "Single",
        "double" => "Double",
        "decimal" => "Decimal",
        "nint" => "IntPtr",
        "nuint" => "UIntPtr",
        _ => return None,
    })
}

fn system(name: &str) -> Ex {
    Ex::Import("System".into(), Some(name.into()))
}

fn instance(class: Ex) -> Ex {
    Ex::Inst(class.into(), Arc::new([]))
}

fn arity(name: &str, n: usize) -> Name {
    if n == 0 {
        name.into()
    } else {
        format!("{name}`{n}").into()
    }
}

/// Is it what an argument has to be, or a part of that?
fn pending(ex: &Ex) -> bool {
    match ex {
        Ex::Want(..) => true,
        Ex::Elem(of) => pending(of),
        _ => false,
    }
}

/// A written type: a class, or something built from others.
enum Shape {
    Class(Ex),
    Other(Ex),
}

impl Shape {
    fn value(self) -> Ex {
        match self {
            Shape::Class(ex) => instance(ex),
            Shape::Other(ex) => ex,
        }
    }

    fn class(self) -> Ex {
        match self {
            Shape::Class(ex) | Shape::Other(ex) => ex,
        }
    }
}

struct Text<'t> {
    toks: Vec<&'t str>,
    at: usize,
    depth: u32,
}

fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(c) = rest.chars().next() {
        let len = if c.is_alphanumeric() || c == '_' || c == '@' {
            rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@'))
                .unwrap_or(rest.len())
        } else if rest.starts_with("//") {
            rest = rest.split_once('\n').map_or("", |r| r.1).trim_start();
            continue;
        } else if rest.starts_with("/*") {
            rest = rest.split_once("*/").map_or("", |r| r.1).trim_start();
            continue;
        } else if rest.starts_with("::") {
            2
        } else {
            c.len_utf8()
        };
        out.push(&rest[..len]);
        rest = rest[len..].trim_start();
    }
    out
}

impl Text<'_> {
    fn eat(&mut self, tok: &str) -> bool {
        let yes = self.toks.get(self.at) == Some(&tok);
        self.at += usize::from(yes);
        yes
    }

    fn word(&mut self) -> Option<&str> {
        let tok = *self.toks.get(self.at)?;
        tok.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '@')
            .then(|| {
                self.at += 1;
                tok.trim_start_matches('@')
            })
    }
}

impl Reader<'_> {
    pub(super) fn sharp(&self) -> bool {
        self.tree.lang == Lang::CSharp
    }

    /// Innermost class around `id`; what a class derives from is read from outside.
    fn sharp_around(&self, id: NodeId) -> u32 {
        let (mut child, mut up) = (id, self.parents[id as usize]);
        if self.tree.node(id).kind == Kind::Class {
            child = up;
            up = if up == NONE {
                NONE
            } else {
                self.parents[up as usize]
            };
        }
        while up != NONE && child != NONE {
            let node = self.tree.node(up);
            let outside = matches!(
                self.tree.node(child).role,
                Role::Base | Role::Decorator | Role::TypeParam
            );
            if node.kind == Kind::Class && !outside {
                return self.class_of[&up];
            }
            child = up;
            up = self.parents[up as usize];
        }
        NONE
    }

    /// The type parameter `name` in reach of `at`, under a name nothing else has:
    /// parts of one class share theirs.
    fn var_of(&self, at: NodeId, name: &str) -> Option<Name> {
        let mut up = at;
        while up != NONE {
            let found = |up: NodeId| {
                self.tree
                    .with_role(up, Role::TypeParam)
                    .any(|t| self.tree.name(t) == name)
            };
            match self.tree.node(up).kind {
                Kind::Function if found(up) => return Some(self.sharp_var(up, name)),
                Kind::Class if found(up) => return Some(self.sharp_var(up, name)),
                _ => up = self.parents[up as usize],
            }
        }
        None
    }

    fn sharp_var(&self, owner: NodeId, name: &str) -> Name {
        let count = self.tree.with_role(owner, Role::TypeParam).count();
        match self.class_of.get(&owner) {
            Some(c) => format!("{name}@{}`{count}", self.unit.classes[*c as usize].path).into(),
            None => {
                let f = &self.unit.functions[self.fn_of[&owner] as usize];
                format!("{name}@{}#{owner}", f.path).into()
            }
        }
    }

    pub(super) fn sharp_vars(&mut self, owner: NodeId) -> Vec<Name> {
        let tree = self.tree;
        let mut out = Vec::new();
        for param in tree.with_role(owner, Role::TypeParam) {
            let name = self.sharp_var(owner, tree.name(param));
            let bounds: Vec<Ex> = tree
                .children(param)
                .filter(|b| {
                    !matches!(
                        tree.name(*b),
                        "class" | "class?" | "notnull" | "default" | "new()"
                    ) && !tree.name(*b).starts_with("allows")
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|b| match tree.name(b) {
                    "struct" | "unmanaged" => instance(system("ValueType")),
                    _ => self.type_at(b),
                })
                .collect();
            if !bounds.is_empty() {
                let ex = Ex::And(bounds.into());
                self.unit.bounds.push(Bound {
                    name: name.clone(),
                    ex,
                    default: Ex::Unknown,
                });
            }
            out.push(name);
        }
        out
    }

    pub(super) fn sharp_ways(&self, class: NodeId) -> Vec<Way> {
        let way = |t| match self.slice(t).split_whitespace().next() {
            Some("in") => Way::In,
            Some("out") => Way::Out,
            _ => Way::None,
        };
        self.tree
            .with_role(class, Role::TypeParam)
            .map(way)
            .collect()
    }

    pub(super) fn sharp_type(&self, at: NodeId, text: &str) -> Ex {
        self.shape(at, text).value()
    }

    fn sharp_class(&self, at: NodeId, text: &str) -> Ex {
        self.shape(at, text).class()
    }

    fn shape(&self, at: NodeId, text: &str) -> Shape {
        let mut t = Text {
            toks: tokens(text),
            at: 0,
            depth: 0,
        };
        self.sharp_spelled(at, &mut t)
    }

    fn sharp_spelled(&self, at: NodeId, t: &mut Text<'_>) -> Shape {
        t.depth += 1;
        if t.depth > 60 {
            t.at = t.toks.len();
            return Shape::Other(Ex::Unknown);
        }
        while matches!(
            t.toks.get(t.at),
            Some(&("ref" | "readonly" | "scoped" | "in" | "out" | "params" | "this"))
        ) {
            t.at += 1;
        }
        let mut out = if t.eat("(") {
            let mut parts = Vec::new();
            while t.at < t.toks.len() && !t.eat(")") {
                let ty = self.sharp_spelled(at, t).value();
                let name = t.word().unwrap_or("").into();
                parts.push((name, ty));
                if !t.eat(",") && t.toks.get(t.at) != Some(&")") {
                    t.at += 1;
                }
            }
            Shape::Other(Ex::Record(parts.into()))
        } else {
            self.path(at, t)
        };
        loop {
            if t.eat("?") {
                out = Shape::Other(Ex::Or(vec![out.value(), Ex::Lit(Op::Null)].into()));
            } else if t.eat("[") {
                while t.at < t.toks.len() && !t.eat("]") {
                    t.at += 1;
                }
                out = Shape::Other(Ex::Seq(Op::ListOf, vec![out.value()].into()));
            } else if t.eat("*") {
                // Code that takes the address of things reads through it; what a
                // library asks for is told apart from the value.
                if self.unit.library {
                    out = Shape::Other(Ex::Import("*".into(), Some("pointer".into())));
                }
            } else {
                break;
            }
        }
        t.depth -= 1;
        out
    }

    fn path(&self, at: NodeId, t: &mut Text<'_>) -> Shape {
        let mut out: Option<Ex> = None;
        let mut root = false;
        loop {
            let Some(word) = t.word().map(str::to_owned) else {
                t.at += 1;
                return Shape::Other(Ex::Unknown);
            };
            if t.eat("::") {
                // `global::`, or the alias of an assembly.
                root = true;
                continue;
            }
            let mut args = Vec::new();
            let mut open = 0;
            if t.eat("<") {
                open = 1;
                while t.at < t.toks.len() && !t.eat(">") {
                    if t.eat(",") {
                        open += 1;
                        continue;
                    }
                    let before = t.at;
                    args.push(self.sharp_spelled(at, t).value());
                    if t.at == before {
                        t.at += 1;
                    }
                }
            }
            let name = arity(&word, args.len().max(open));
            let last = !t.eat(".");
            let class = match out {
                Some(outer) => Ex::Member(outer.into(), name),
                None if root => Ex::Import(name, None),
                None if last && open == 0 => match (&*word, keyword(&word)) {
                    (_, Some(class)) => return Shape::Class(system(class)),
                    ("void", _) => return Shape::Other(Ex::Lit(Op::Void)),
                    ("var" | "dynamic", _) => return Shape::Other(Ex::Unknown),
                    _ => match self.var_of(at, &word) {
                        Some(var) => return Shape::Other(Ex::Var(var)),
                        None => Ex::Within(self.sharp_around(at), name, true),
                    },
                },
                None => Ex::Within(self.sharp_around(at), name, true),
            };
            let class = if args.is_empty() {
                class
            } else {
                Ex::Given(class.into(), args.into())
            };
            if last {
                return Shape::Class(class);
            }
            out = Some(class);
        }
    }

    /// `using X = A.B<C>;`, and which modules every file of the project sees.
    pub(super) fn sharp_import(&mut self, id: NodeId) {
        let tree = self.tree;
        let path = self.name_of(id);
        let text = self.slice(id);
        let mark = if text.trim_start().starts_with("global") {
            "global "
        } else {
            ""
        };
        self.unit.uses.push(path.clone());
        for name in tree.children(id) {
            match tree.child(name, Role::Target) {
                Some(alias) => {
                    let ex = self.sharp_class(0, &path);
                    let alias = format!("{mark}{}", tree.name(alias));
                    self.unit.exports.push((alias.into(), ex));
                }
                None => self.unit.stars.push(format!("{mark}{path}").into()),
            }
        }
    }

    /// `checked(x)` and `nameof(x)` look like calls and call nothing.
    pub(super) fn is_site(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        node.kind == Kind::Call
            && !(self.sharp()
                && (node.is(flag::MACRO)
                    || self.tree.child(id, Role::Callee).is_some_and(|c| {
                        self.tree.node(c).kind == Kind::Name && self.tree.name(c) == "nameof"
                    })))
    }

    /// Name that no local variable holds.
    pub(super) fn sharp_free(&self, at: NodeId, name: &str) -> Ex {
        match keyword(name) {
            Some(class) => system(class),
            None => Ex::Within(self.sharp_around(at), name.into(), false),
        }
    }

    /// Is a variable of the statements of a program visible at `at`?
    pub(super) fn sharp_top(&self, at: NodeId) -> bool {
        self.sharp_around(at) == NONE
    }

    pub(super) fn sharp_call(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let Some(callee) = tree.child(id, Role::Callee) else {
            return Ex::Unknown;
        };
        let types: Vec<_> = tree.with_role(id, Role::Type).collect();
        let node = *tree.node(callee);
        let what = if !tree.node(id).is(flag::NEW) {
            self.ex(callee)
        } else if node.kind == Kind::Name && tree.name(callee).is_empty() {
            return self.wanted(id).unwrap_or(Ex::Unknown);
        } else {
            self.sharp_built(callee, types.len())
        };
        if types.is_empty() {
            return what;
        }
        let types = types.into_iter().map(|t| self.type_at(t)).collect();
        Ex::Given(what.into(), types)
    }

    /// `global` in `global::A.B`, or the alias of an assembly.
    fn rooted(&self, id: NodeId) -> bool {
        let rest = self.source.get(self.tree.node(id).end as usize..);
        self.tree.node(id).kind == Kind::Name
            && rest.is_some_and(|r| r.trim_start().starts_with("::"))
    }

    /// The class named by the callee of `new`.
    fn sharp_built(&mut self, id: NodeId, args: usize) -> Ex {
        let tree = self.tree;
        let name = tree.name(id);
        match (tree.node(id).kind, tree.child(id, Role::Object)) {
            (Kind::Member, Some(object)) if self.rooted(object) => {
                Ex::Import(arity(name, args), None)
            }
            (Kind::Member, Some(object)) => {
                // `new Outer<T>.Inner()`: the outer arguments are on the outer name.
                let types: Vec<_> = tree.with_role(object, Role::Type).collect();
                let mut outer = self.sharp_built(object, types.len());
                if !types.is_empty() {
                    let types = types.into_iter().map(|t| self.type_at(t)).collect();
                    outer = Ex::Given(outer.into(), types);
                }
                Ex::Member(outer.into(), arity(name, args))
            }
            (Kind::Type, _) => self.sharp_class(id, self.slice(id)),
            _ if name.contains(['[', '(', '*', '<']) => self.sharp_class(id, name),
            _ => match keyword(name) {
                Some(class) => system(class),
                None => match self.var_of(id, name) {
                    Some(var) if args == 0 => Ex::Var(var),
                    _ => Ex::Within(self.sharp_around(id), arity(name, args), true),
                },
            },
        }
    }

    /// The type that where `id` stands asks for.
    pub(super) fn wanted(&mut self, id: NodeId) -> Option<Ex> {
        let tree = self.tree;
        let up = *self.parents.get(id as usize)?;
        if up == NONE {
            return None;
        }
        let node = *tree.node(up);
        let role = tree.node(id).role;
        let typed = |r: &mut Self| tree.child(up, Role::Type).map(|t| r.type_at(t));
        match node.kind {
            Kind::Call if role == Role::Arg => {
                let site = *self.call_of.get(&up)?;
                let at = tree.with_role(up, Role::Arg).position(|a| a == id)?;
                Some(Ex::Want(site, at as u16))
            }
            Kind::NamedArg => self.wanted(up),
            Kind::Unary if matches!(node.op, Op::NonNull | Op::RefMut | Op::Ref) => self.wanted(up),
            Kind::If if role != Role::Cond => self.wanted(up),
            Kind::Case if role == Role::Body => self.wanted(up),
            Kind::Switch if role == Role::Case => self.wanted(up),
            Kind::Binary if node.op == Op::Nullish && role == Role::Right => {
                tree.child(up, Role::Left).map(|l| self.ex(l))
            }
            Kind::Let | Kind::Item | Kind::Cast if role == Role::Value => typed(self),
            Kind::Param if role == Role::Default => typed(self),
            Kind::Assign if role == Role::Value => tree.child(up, Role::Target).map(|t| self.ex(t)),
            Kind::Return => {
                let f = self.inside[up as usize];
                let f = (f != NONE).then(|| self.unit.functions[f as usize].node)?;
                let ty = tree.child(f, Role::Type).map(|t| self.type_at(t))?;
                Some(if tree.node(f).is(flag::ASYNC) {
                    Ex::Await(ty.into())
                } else {
                    ty
                })
            }
            Kind::Entry if role == Role::Value => {
                let of = self.parents[up as usize];
                let ty = self.ex(of);
                if node.sym != NONE {
                    Some(Ex::Member(ty.into(), self.name_of(up)))
                } else {
                    Some(Ex::Index(ty.into(), None))
                }
            }
            Kind::List | Kind::Composite if role == Role::Child => {
                let ty = if node.kind == Kind::List && self.slice(up).starts_with('[') {
                    self.wanted(up).unwrap_or(Ex::Unknown)
                } else {
                    self.ex(up)
                };
                Some(Ex::Elem(ty.into()))
            }
            _ => None,
        }
    }

    /// The value a pattern is held against.
    fn matched(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let mut at = id;
        loop {
            let up = self.parents[at as usize];
            if up == NONE {
                return Ex::Unknown;
            }
            let node = *tree.node(up);
            match (node.kind, tree.node(at).role) {
                (Kind::Item, Role::Value) => at = up,
                (Kind::Unary | Kind::Set, _) => at = up,
                (Kind::Binary, _) if node.op == Op::And => at = up,
                (Kind::Binary, Role::Right) => {
                    return tree
                        .child(up, Role::Left)
                        .map_or(Ex::Unknown, |l| self.ex(l))
                }
                (Kind::Case, Role::Pattern) => {
                    let switch = self.parents[up as usize];
                    return tree
                        .child(switch, Role::Subject)
                        .map_or(Ex::Unknown, |s| self.ex(s));
                }
                (Kind::Entry, Role::Value) if node.sym != NONE => {
                    let of = self.parents[up as usize];
                    let of = self.ex(of);
                    return Ex::Member(of.into(), self.name_of(up));
                }
                _ => return Ex::Unknown,
            }
        }
    }

    /// Expressions that C# reads its own way.
    pub(super) fn sharp_ex(&mut self, id: NodeId) -> Option<Ex> {
        let tree = self.tree;
        let node = *tree.node(id);
        let value = |r: &mut Self| tree.child(id, Role::Value).map_or(Ex::Unknown, |v| r.ex(v));
        Some(match node.kind {
            Kind::Name => match keyword(tree.name(id)) {
                Some(class) => system(class),
                // `Pool<int>.Create()`
                None if node.role == Role::Object => {
                    let types: Vec<_> = tree.with_role(id, Role::Type).collect();
                    if types.is_empty() {
                        return None;
                    }
                    let class = self.sharp_built(id, types.len());
                    Ex::Given(
                        class.into(),
                        types.into_iter().map(|t| self.type_at(t)).collect(),
                    )
                }
                None => return None,
            },
            Kind::Member if node.role == Role::Object && tree.child(id, Role::Type).is_some() => {
                let types: Vec<_> = tree.with_role(id, Role::Type).collect();
                let class = self.sharp_built(id, types.len());
                Ex::Given(
                    class.into(),
                    types.into_iter().map(|t| self.type_at(t)).collect(),
                )
            }
            Kind::Literal => {
                let text = tree.name(id).to_ascii_lowercase();
                let hex = text.starts_with("0x");
                let ends = |s: &str| text.ends_with(s);
                match node.op {
                    Op::Char => instance(system("Char")),
                    Op::Int if ends("ul") || ends("lu") => instance(system("UInt64")),
                    Op::Int if ends("u") => instance(system("UInt32")),
                    Op::Int if ends("l") => instance(system("Int64")),
                    Op::Int | Op::Float if !hex && ends("f") => instance(system("Single")),
                    Op::Int | Op::Float if !hex && ends("m") => instance(system("Decimal")),
                    Op::Int if !hex && ends("d") => instance(system("Double")),
                    // `default` takes the type of its place.
                    Op::Null if text.starts_with("default") => {
                        self.wanted(id).unwrap_or(Ex::Lit(Op::Null))
                    }
                    _ => return None,
                }
            }
            Kind::Call => {
                let callee = tree.child(id, Role::Callee)?;
                match (self.call_of.get(&id).copied(), tree.name(callee)) {
                    (Some(site), "") if node.is(flag::NEW) => {
                        // `new()` as an argument: do not ask the call for itself.
                        match self.wanted(id) {
                            Some(place @ Ex::Want(..)) => place,
                            _ => Ex::Site(site),
                        }
                    }
                    (Some(site), _) => Ex::Site(site),
                    (None, "nameof") => Ex::Lit(Op::Str),
                    (None, "default") => match tree.child(id, Role::Type) {
                        Some(ty) => self.type_at(ty),
                        None => Ex::Unknown,
                    },
                    _ => tree
                        .child(id, Role::Arg)
                        .map_or(Ex::Unknown, |a| self.ex(a)),
                }
            }
            Kind::Member if tree.child(id, Role::Object).is_some_and(|o| self.rooted(o)) => {
                Ex::Import(self.name_of(id), None)
            }
            Kind::Member if node.is(flag::OPTIONAL) => {
                let object = tree
                    .child(id, Role::Object)
                    .map_or(Ex::Unknown, |o| self.ex(o));
                Ex::Member(Ex::Unwrap(object.into()).into(), self.name_of(id))
            }
            Kind::Unary if node.op == Op::TypeOf => instance(system("Type")),
            Kind::Unary if node.op == Op::NonNull => value(self),
            Kind::Index => {
                let object = tree
                    .child(id, Role::Object)
                    .map_or(Ex::Unknown, |o| self.ex(o));
                let index = tree.child(id, Role::Index).map(|i| tree.node(i).kind);
                match index {
                    Some(Kind::Slice | Kind::Range) => object,
                    // `F<int>` alone: a chosen generic.
                    Some(Kind::Type) => object,
                    _ => Ex::Index(object.into(), None),
                }
            }
            Kind::Tuple => {
                let kids: Vec<_> = tree.children(id).collect();
                Ex::Record(
                    kids.into_iter()
                        .map(|k| {
                            let named = matches!(
                                tree.node(k).kind,
                                Kind::NamedArg | Kind::Name | Kind::Member
                            );
                            let name = if named { self.name_of(k) } else { "".into() };
                            (name, self.ex(k))
                        })
                        .collect(),
                )
            }
            Kind::Composite => {
                if let Some(ty) = tree.child(id, Role::Type) {
                    return Some(self.type_at(ty));
                }
                let kids: Vec<_> = tree.children(id).collect();
                if let Some(first) = kids.first() {
                    if tree.node(*first).kind == Kind::Spread {
                        return tree.child(*first, Role::Value).map(|v| self.ex(v));
                    }
                }
                let text = self.slice(id);
                if !text.starts_with("new") {
                    // A pattern or a nested initialiser.
                    return Some(match self.wanted(id) {
                        Some(ty) if tree.node(id).role != Role::Pattern => ty,
                        _ => self.matched(id),
                    });
                }
                if !text[3..].trim_start().starts_with('{') {
                    return self.wanted(id).or(Some(Ex::Unknown));
                }
                Ex::Record(
                    kids.into_iter()
                        .map(|k| {
                            let value = tree.child(k, Role::Value);
                            let name = match (tree.node(k).sym, value) {
                                (NONE, Some(v)) if tree.node(v).kind == Kind::Member => {
                                    self.name_of(v)
                                }
                                (NONE, _) => "".into(),
                                _ => self.name_of(k),
                            };
                            (name, value.map_or(Ex::Unknown, |v| self.ex(v)))
                        })
                        .collect(),
                )
            }
            Kind::List if self.slice(id).starts_with('[') => match self.wanted(id) {
                // Several methods may take it: what it holds chooses.
                Some(ty) if pending(&ty) => {
                    let kids: Vec<_> = tree.children(id).collect();
                    let each = |r: &mut Self, k: NodeId| match tree.child(k, Role::Value) {
                        Some(all) if tree.node(k).kind == Kind::Spread => {
                            Ex::Elem(r.ex(all).into())
                        }
                        _ => match r.ex(k) {
                            ex if pending(&ex) => Ex::Unknown,
                            ex => ex,
                        },
                    };
                    Ex::Seq(Op::SetOf, kids.into_iter().map(|k| each(self, k)).collect())
                }
                ty => ty.unwrap_or(Ex::Unknown),
            },
            Kind::Comp => {
                let value = value(self);
                match tree.child(id, Role::Key) {
                    Some(key) => {
                        let key = self.ex(key);
                        let group = Ex::Import("System.Linq".into(), Some("IGrouping`2".into()));
                        let group = Ex::Given(group.into(), vec![key, value].into());
                        Ex::Seq(Op::Generator, vec![instance(group)].into())
                    }
                    None => Ex::Seq(Op::Generator, vec![value].into()),
                }
            }
            Kind::Binary => {
                use Op::*;
                match node.op {
                    Eq | Ne | Lt | Le | Gt | Ge | Is | IsNot | InstanceOf | And | Or => {
                        Ex::Lit(Bool)
                    }
                    op => {
                        let left = tree
                            .child(id, Role::Left)
                            .map_or(Ex::Unknown, |s| self.ex(s));
                        let right = tree
                            .child(id, Role::Right)
                            .map_or(Ex::Unknown, |s| self.ex(s));
                        match (op, &left, &right) {
                            (Add, Ex::Lit(Str), _) | (Add, _, Ex::Lit(Str)) => Ex::Lit(Str),
                            (_, Ex::Lit(l), Ex::Lit(r)) if l == r => left,
                            _ => Ex::Op(op, left.into(), right.into()),
                        }
                    }
                }
            }
            Kind::Type if node.role == Role::Object => self.sharp_class(id, self.slice(id)),
            // `out var x`, `out int x`
            Kind::Let => match tree.child(id, Role::Type) {
                Some(ty) => self.type_at(ty),
                None => self.wanted(id).unwrap_or(Ex::Unknown),
            },
            Kind::Assign => tree
                .child(id, Role::Target)
                .map_or(Ex::Unknown, |t| self.ex(t)),
            // Never comes back.
            Kind::Throw => Ex::Lit(Op::None),
            _ => return None,
        })
    }

    /// What the header of a class says and the tree does not.
    pub(super) fn sharp_header(&self, id: NodeId) -> (bool, bool) {
        // Attributes come first.
        let start = self
            .tree
            .with_role(id, Role::Decorator)
            .map(|d| self.tree.node(d).end)
            .max()
            .unwrap_or(self.tree.node(id).start);
        let head = self
            .source
            .get(start as usize..self.tree.node(id).end as usize)
            .unwrap_or("")
            .trim_start_matches([')', ']', ' ', '\r', '\n', '\t']);
        let end = head.find(['{', ';', '(', ':', '<']).unwrap_or(head.len());
        let has = |w: &str| {
            head[..end]
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|x| x == w)
        };
        (has("partial"), has("struct") || has("enum"))
    }

    /// `{ …; throw x; }`: fits a delegate with or without a result.
    pub(super) fn sharp_throws(&self, id: NodeId) -> bool {
        let last = |b| self.tree.children(b).last();
        self.tree.node(id).is(flag::LAMBDA)
            && self
                .tree
                .child(id, Role::Body)
                .and_then(last)
                .is_some_and(|s| self.tree.node(s).kind == Kind::Throw)
    }

    /// An explicit conversion is no way to pass an argument.
    pub(super) fn sharp_name(&self, id: NodeId, written: &Name) -> Name {
        match written.strip_prefix("operator ") {
            Some(ty) if self.head(id).split_whitespace().any(|w| w == "explicit") => {
                format!("explicit {ty}").into()
            }
            _ => written.clone(),
        }
    }

    /// The declaration up to its parameters, without its attributes.
    fn head(&self, id: NodeId) -> &str {
        let node = self.tree.node(id);
        let start = self
            .tree
            .with_role(id, Role::Decorator)
            .map(|d| self.tree.node(d).end)
            .max()
            .unwrap_or(node.start);
        let head = self
            .source
            .get(start as usize..node.end as usize)
            .unwrap_or("");
        &head[..head.find(['{', ';', '(', '=']).unwrap_or(head.len())]
    }

    /// `[OverloadResolutionPriority(-1)]`
    pub(super) fn sharp_priority(&self, id: NodeId) -> i8 {
        self.tree
            .with_role(id, Role::Decorator)
            .map(|d| self.slice(d))
            .filter(|text| text.contains("OverloadResolutionPriority"))
            .find_map(|text| {
                let (_, rest) = text.split_once('(')?;
                rest.split(')').next()?.trim().parse().ok()
            })
            .unwrap_or(0)
    }

    pub(super) fn sharp_overrides(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        if node.is(flag::LAMBDA) || node.is(flag::STATIC) {
            return false;
        }
        self.head(id).split_whitespace().any(|w| w == "override")
    }

    /// Parameters of a primary constructor are in reach of the whole class.
    pub(super) fn sharp_primary(&self, id: NodeId) -> Vec<(Name, Ex)> {
        let tree = self.tree;
        let Some(body) = tree.child(id, Role::Body) else {
            return Vec::new();
        };
        let Some(first) = tree.children(body).next() else {
            return Vec::new();
        };
        let node = tree.node(first);
        let written = self.slice(first).starts_with('(');
        if node.kind != Kind::Function || !node.is(flag::CONSTRUCTOR) || !written {
            return Vec::new();
        }
        let f = &self.unit.functions[self.fn_of[&first] as usize];
        f.params
            .iter()
            .filter_map(|p| Some((p.name.clone(), p.ty.clone()?)))
            .collect()
    }
}
