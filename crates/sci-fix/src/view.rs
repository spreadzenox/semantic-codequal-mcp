//! A function as the writer sees it: where it lives, what it receives, and
//! the lines it stands on.
use crate::lang::{facts, Facts};
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::HashSet;

/// What a function is called on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Free,
    Object,
    /// Python's `cls`.
    Class,
    Static,
}

pub struct Param<'a> {
    pub name: &'a str,
    pub node: NodeId,
    pub rest: bool,
    /// Given by name only.
    pub keyword: bool,
}

pub struct Func<'a> {
    pub text: &'a Text,
    pub node: NodeId,
    pub name: String,
    /// What holds it, when its name is that of what holds it and not of the
    /// function itself: no call to that name can be written for it.
    pub holder: Option<String>,
    /// The class it belongs to, as written.
    pub owner: String,
    /// The nearest function, class or file around it.
    pub scope: NodeId,
    pub held: Held,
    /// The parameter that holds the object.
    pub receiver: Option<&'a str>,
    pub params: Vec<Param<'a>>,
    pub body: NodeId,
    /// The statement that declares it: itself, or `const f = …`.
    pub anchor: NodeId,
}

impl<'a> Func<'a> {
    pub fn of(text: &'a Text, node: NodeId) -> Result<Self, String> {
        let tree = &text.tree;
        let n = tree.node(node);
        let full = text.name(node);
        let body = tree.child(node, Role::Body).ok_or("it has no body")?;
        let (mut owner, mut name) = (String::new(), full.clone());
        if let Some((o, m)) = full.rsplit_once('.').filter(|_| !tree.name(node).is_empty()) {
            (owner, name) = (o.to_owned(), m.to_owned());
        }
        let mut anchor = node;
        while matches!(tree.node(text.parents[anchor as usize]).kind, Kind::Let | Kind::Assign) {
            anchor = text.parents[anchor as usize];
        }
        let mut scope = text.parents[anchor as usize];
        // A namespace holds names; Ruby's modules hold methods.
        let namespace = |n: NodeId| tree.node(n).op == Op::Namespace && tree.lang != Lang::Ruby;
        while !matches!(tree.node(scope).kind, Kind::Function | Kind::Class | Kind::Module)
            || namespace(scope) && tree.lang != Lang::Rust
        {
            scope = text.parents[scope as usize];
        }
        let class = tree.node(scope).kind == Kind::Class && !namespace(scope);
        if class && owner.is_empty() {
            owner = tree.name(scope).to_owned();
        }
        let decorated = |what: &str| tree.with_role(node, Role::Decorator).any(|d| tree.name(d) == what);
        let mut params: Vec<NodeId> = tree.with_role(node, Role::Param).collect();
        let held = match tree.lang {
            Lang::Python if class && decorated("staticmethod") => Held::Static,
            Lang::Python if class && (decorated("classmethod") || name == "__new__") => Held::Class,
            Lang::Python if class => Held::Object,
            Lang::Python => Held::Free,
            Lang::Go | Lang::Rust if n.is(flag::METHOD) => Held::Object,
            _ if owner.is_empty() => Held::Free,
            Lang::Rust => Held::Static,
            _ if n.is(flag::STATIC) => Held::Static,
            _ => Held::Object,
        };
        let mut receiver = None;
        let carried = matches!(tree.lang, Lang::Python | Lang::Go | Lang::Rust);
        if carried && matches!(held, Held::Object | Held::Class) && !params.is_empty() {
            receiver = Some(tree.name(params.remove(0)));
        }
        let mut keyword = false;
        let params = params
            .into_iter()
            .filter_map(|p| {
                let (q, name) = (tree.node(p), tree.name(p));
                if name == "*" || name == "/" {
                    keyword |= name == "*";
                    return None;
                }
                let slice = &text.source[q.start as usize..q.end as usize];
                let named = tree.lang == Lang::Ruby && slice.split_once(':').is_some_and(|(n, _)| n == name);
                let rest = q.is(flag::VARIADIC);
                let out = Param {
                    name,
                    node: p,
                    rest,
                    keyword: keyword && !rest || named,
                };
                keyword |= tree.lang == Lang::Python && rest;
                Some(out)
            })
            .collect();
        let holder = text.inside(node);
        Ok(Self { text, node, name, holder, owner, scope, held, receiver, params, body, anchor })
    }

    pub fn facts(&self) -> &'static Facts {
        facts(self.text.tree.lang)
    }

    pub fn is(&self, flag: u16) -> bool {
        self.text.tree.node(self.node).is(flag)
    }

    pub fn slice(&self, node: NodeId) -> &'a str {
        slice(self.text, node)
    }

    pub fn has(&self, test: impl Fn(Kind) -> bool) -> bool {
        self.text.tree.subtree(self.body).any(|n| test(self.text.tree.node(n).kind))
    }

    /// The first statement that does something, and the end of the last one.
    pub fn code(&self) -> Option<(usize, usize)> {
        let tree = &self.text.tree;
        let doc = |n: NodeId| tree.node(n).kind == Kind::Literal && tree.node(n).op == Op::Str;
        let mut statements = tree.children(self.body).filter(|n| !(tree.lang == Lang::Python && doc(*n)));
        let first = statements.next()?;
        let source = &self.text.source;
        let body = tree.node(self.body);
        let (from, mut to) = (body.start as usize, body.end as usize);
        let start = self.first(first).max(from);
        if source[from..].starts_with('{') && source[..to].ends_with('}') {
            to = from + source[from..to - 1].trim_end().len();
        }
        Some((start, to))
    }

    /// Where a statement starts: a tree may begin at its first operand.
    fn first(&self, node: NodeId) -> usize {
        let at = self.text.tree.node(node).start as usize;
        let line = line_start(&self.text.source, at);
        let open = self.text.source[line..at].trim();
        // `(await f()).x`: what the tree leaves out still belongs to it.
        if open.chars().all(|c| "(![{*&-+".contains(c)) || matches!(open, "return" | "await" | "return await") {
            line + (self.text.source[line..at].len() - self.text.source[line..at].trim_start().len())
        } else {
            at
        }
    }

    /// Does it give a value?
    pub fn returns(&self) -> bool {
        let tree = &self.text.tree;
        match tree.lang {
            Lang::Go => tree.child(self.node, Role::Type).is_some(),
            Lang::Swift => tree.child(self.node, Role::Type).is_some_and(|t| !matches!(tree.name(t), "Void" | "()")),
            Lang::Rust => tree.child(self.node, Role::Type).is_some_and(|t| tree.name(t) != "()"),
            Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java => {
                let ty = tree.child(self.node, Role::Type).map_or("void", |t| tree.name(t));
                !(ty.ends_with("void") || self.is(flag::ASYNC) && matches!(ty, "Task" | "ValueTask"))
            }
            _ => {
                let mut at = self.body;
                let end = at + tree.node(at).size;
                while at < end {
                    let n = tree.node(at);
                    if n.kind == Kind::Return && n.size > 1 {
                        return true;
                    }
                    at += if n.kind == Kind::Function { n.size } else { 1 };
                }
                false
            }
        }
    }
}

pub fn slice(text: &Text, node: NodeId) -> &str {
    let n = text.tree.node(node);
    &text.source[n.start as usize..n.end as usize]
}

pub fn line_start(source: &str, at: usize) -> usize {
    // On bytes: `at` may be inside of a letter.
    source.as_bytes()[..at].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)
}

/// After the end of the line.
pub fn line_end(source: &str, at: usize) -> usize {
    source.as_bytes()[at..].iter().position(|b| *b == b'\n').map_or(source.len(), |i| at + i + 1)
}

pub fn indent(source: &str, at: usize) -> &str {
    let line = &source[line_start(source, at)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Names a subtree binds: parameters, variables, nested functions.
pub fn bound(text: &Text, roots: &[NodeId]) -> HashSet<String> {
    let tree = &text.tree;
    let declares = matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php);
    let mut out = HashSet::new();
    let mut outer = HashSet::new();
    for root in roots {
        for id in tree.subtree(*root) {
            let n = tree.node(id);
            let above = text.parents[id as usize];
            let up = if above == NONE { Kind::Module } else { tree.node(above).kind };
            match n.kind {
                Kind::Param | Kind::Function | Kind::Class if n.sym != NONE => {
                    out.insert(tree.name(id).to_owned());
                }
                Kind::ScopeDecl if n.op != Op::Using => {
                    outer.extend(tree.children(id).map(|c| tree.name(c).to_owned()));
                }
                _ => {}
            }
            let target = n.role == Role::Target
                && (declares || up != Kind::Assign && !(up == Kind::Loop && tree.lang == Lang::C))
                || tree.lang != Lang::Swift && n.role == Role::Pattern && matches!(up, Kind::Param | Kind::Case);
            if target {
                for t in names(text, id) {
                    out.insert(tree.name(t).to_owned());
                }
            }
        }
    }
    out.retain(|n| !outer.contains(n));
    out
}

/// The variables of a target: `a`, `(a, b)`, `{ a, b: c }`; not `a.b`, `a[i]`.
pub fn names(text: &Text, target: NodeId) -> Vec<NodeId> {
    let tree = &text.tree;
    let mut out = Vec::new();
    let mut at = target;
    let end = target + tree.node(target).size;
    while at < end {
        let n = tree.node(at);
        match n.kind {
            Kind::Name => out.push(at),
            Kind::Member | Kind::Index | Kind::Call | Kind::Type | Kind::Literal => {
                at += n.size;
                continue;
            }
            _ if n.role == Role::Default || n.role == Role::Key => {
                at += n.size;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    out
}
