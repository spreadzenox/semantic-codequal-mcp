//! Two pieces of code walked together: the same but for the names of their
//! variables, and for values that can become parameters.
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::{HashMap, HashSet};

pub struct Aligned {
    /// Variables of the left, and what the right calls them.
    pub names: HashMap<String, String>,
    /// Values that differ, on the left and on the right.
    pub holes: Vec<(NodeId, NodeId)>,
}

#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub text: &'a Text,
    pub roots: &'a [NodeId],
    /// Names bound there: they may differ.
    pub bound: &'a HashSet<String>,
    /// Its own name: a function that calls itself.
    pub own: &'a str,
}

struct Walk<'a> {
    a: Side<'a>,
    b: Side<'a>,
    to: HashMap<String, String>,
    from: HashMap<String, String>,
    /// What was put in both, in order, to take it back.
    made: Vec<(String, String)>,
    holes: Vec<(NodeId, NodeId)>,
}

pub fn align(a: Side, b: Side) -> Option<Aligned> {
    if a.text.tree.lang.family() != b.text.tree.lang.family() || a.roots.len() != b.roots.len() {
        return None;
    }
    let mut walk = Walk { a, b, to: HashMap::new(), from: HashMap::new(), made: Vec::new(), holes: Vec::new() };
    // Parameters first: they name the variables of the body.
    if !a.roots.iter().zip(b.roots).all(|(x, y)| walk.same(*x, *y)) {
        return None;
    }
    let (left, right) = (said(a, &walk.holes.iter().map(|h| h.0).collect()), said(b, &walk.holes.iter().map(|h| h.1).collect()));
    let same = |x: &String, y: &String| walk.to.get(x).is_some_and(|n| n == y) || x == y || x == a.own && y == b.own;
    (left.len() == right.len() && left.iter().zip(&right).all(|(x, y)| same(x, y))).then_some(Aligned { names: walk.to, holes: walk.holes })
}

/// What the text says, word by word and sign by sign, without its comments and
/// what differs. A tree leaves some out: `round::<f32>()` and `round::<f64>()`
/// have one. All that the copies say must be in what is written for them.
fn said(s: Side, holes: &HashSet<NodeId>) -> Vec<String> {
    let mut out = Vec::new();
    for (i, root) in s.roots.iter().enumerate() {
        // `#[cfg(windows)]` stands between two statements.
        let next = s.roots.get(i + 1).filter(|n| {
            let up = s.text.parents[**n as usize];
            up == s.text.parents[*root as usize] && up != NONE && s.text.tree.node(up).kind == Kind::Block
        });
        let n = s.text.tree.node(*root);
        out.extend(tokens(s.text, *root, (n.start as usize, next.map_or(n.end, |n| s.text.tree.node(*n).start) as usize), holes));
    }
    out
}

/// The words and signs from one place to another, inside of a node.
pub fn tokens(text: &Text, within: NodeId, (from, to): (usize, usize), holes: &HashSet<NodeId>) -> Vec<String> {
    let (tree, source) = (&text.tree, &text.source);
    let script = matches!(tree.lang, Lang::JavaScript | Lang::TypeScript);
    let mut whole: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let mut inside = 0;
    for id in tree.subtree(within) {
        let n = tree.node(id);
        let (start, end) = (n.start as usize, n.end as usize);
        if id < inside {
            continue;
        }
        if holes.contains(&id) {
            // `of` of `of text: String` starts where its parameter does.
            if n.kind == Kind::Param {
                inside = id + n.size;
            }
            let up = text.parents[id as usize];
            // `{ dir }` is `{ dir: dir }`.
            let short = up != NONE && tree.node(up).kind == Kind::Entry && (tree.node(up).start, tree.node(up).end) == (n.start, n.end);
            whole.push((start, end, if short { vec![tree.name(up).to_owned(), ":".into()] } else { Vec::new() }));
        } else if is_label(text, id) {
            whole.push((start, end, Vec::new()));
        } else if n.kind == Kind::Template {
            // The walk has compared what is around its parts.
            whole.push((start, end, Vec::new()));
        } else if n.kind == Kind::Literal && !matches!(n.op, Op::Int | Op::Float | Op::Bool | Op::Null) {
            let own = source[start..end].to_owned();
            let up = text.parents[id as usize];
            if tree.lang == Lang::Python && n.op == Op::Str && up != NONE && tree.node(up).kind == Kind::Block {
                whole.push((start, end, Vec::new()));
                continue;
            }
            whole.push((start, end, vec![if script || tree.lang == Lang::Python { own.replace('\'', "\"") } else { own }]));
        }
    }
    whole.sort_unstable();
    let marks: &[(&str, &str)] = match tree.lang {
        Lang::Python | Lang::Ruby => &[("#", "\n")],
        Lang::Php => &[("//", "\n"), ("# ", "\n"), ("/*", "*/")],
        _ => &[("//", "\n"), ("/*", "*/")],
    };
    let mut out = Vec::new();
    let mut at = from;
    let mut next = 0;
    while at < to {
        while next < whole.len() && whole[next].0 < at { next += 1; }
        if next < whole.len() && whole[next].0 == at && whole[next].1 > at {
            out.extend(whole[next].2.clone());
            at = whole[next].1;
            continue;
        }
        let rest = &source[at..to];
        if let Some((_, close)) = marks.iter().find(|m| rest.starts_with(m.0)) {
            at += rest.find(close).map_or(rest.len(), |i| i + close.len());
            continue;
        }
        let word = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        // What differs may start inside of what looks like one word: `u"a"`.
        let word = whole.get(next).map_or(word, |l| word.min(l.0 - at));
        if word > 0 {
            // Nothing writes to a `const`, or it would not have run.
            out.push(if script && &rest[..word] == "const" { "let".into() } else { rest[..word].to_owned() });
            at += word;
            continue;
        }
        let sign = rest.chars().next().unwrap_or(' ');
        // Those that a formatter adds or takes.
        if !sign.is_whitespace() && !";,(){}\\".contains(sign) {
            out.push(sign.into());
        }
        at += sign.len_utf8();
    }
    out
}

impl Walk<'_> {
    fn node(&mut self, x: NodeId, y: NodeId) -> bool {
        let saved = (self.made.len(), self.holes.len());
        if stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || self.same(x, y)) {
            return true;
        }
        for (ours, theirs) in self.made.drain(saved.0..) {
            self.to.remove(&ours);
            self.from.remove(&theirs);
        }
        self.holes.truncate(saved.1);
        // A value inside of a macro may have to be a literal.
        let fits = |s: &Side, n: NodeId| {
            let tree = &s.text.tree;
            let (node, above) = (tree.node(n), s.text.parents[n as usize]);
            let up = if above == NONE { Kind::Module } else { tree.node(above).kind };
            constant(s, n)
                && !matches!(node.role, Role::Target | Role::Type | Role::Body | Role::Pattern | Role::Key | Role::Default)
                && !(up == Kind::Block || up == Kind::Template || up == Kind::Import || up == Kind::Case)
                && !(up == Kind::Call && (tree.node(above).is(flag::MACRO)
                    || node.op == Op::Str && tree.child(above, Role::Callee).is_some_and(|c| format(tree.lang, tree.name(c)))))
                && (node.role != Role::Callee || match tree.lang {
                    Lang::Python => true,
                    // `a.b` alone forgets `a`.
                    Lang::JavaScript | Lang::Go => node.kind == Kind::Name,
                    _ => false,
                })
        };
        let fits = fits(&self.a, x) && fits(&self.b, y);
        if fits {
            self.holes.push((x, y));
        }
        fits
    }

    fn same(&mut self, x: NodeId, y: NodeId) -> bool {
        let (ta, tb) = (&self.a.text.tree, &self.b.text.tree);
        let (n, m) = (*ta.node(x), *tb.node(y));
        if n.kind != m.kind || n.op != m.op || n.flags != m.flags || n.role != m.role {
            return false;
        }
        let (i, j) = (ta.name(x), tb.name(y));
        match n.kind {
            Kind::Name | Kind::Param | Kind::Function if !(n.kind == Kind::Name && n.role == Role::Pattern) => {
                // What a class holds is called from elsewhere: `read` is not `__invoke`.
                if i != j && (held(self.a.text, x) || held(self.b.text, y)) {
                    return false;
                }
                match (self.a.bound.contains(i), self.b.bound.contains(j)) {
                    (true, true) => {
                        match (self.to.get(i), self.from.get(j)) {
                            (Some(x), Some(y)) if x == j && y == i => {}
                            (None, None) => {
                                self.to.insert(i.into(), j.into());
                                self.from.insert(j.into(), i.into());
                                self.made.push((i.into(), j.into()));
                            }
                            _ => return false,
                        }
                    }
                    (false, false) => {
                        if i != j && (i != self.a.own || j != self.b.own) {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
            Kind::Opaque | Kind::Unread => {
                let words = |t, n| crate::view::slice(t, n).split_whitespace().collect::<String>();
                return words(self.a.text, x) == words(self.b.text, y);
            }
            Kind::Template => {
                let around = |s: &Side, id: NodeId| {
                    let (tree, start) = (&s.text.tree, s.text.tree.node(id).start as usize);
                    let mut text = crate::view::slice(s.text, id).to_owned();
                    for p in tree.with_role(id, Role::Part).collect::<Vec<_>>().into_iter().rev() {
                        let p = tree.node(p);
                        // The body of a heredoc is not where it is named.
                        let (from, to) = ((p.start as usize).checked_sub(start)?, (p.end as usize).checked_sub(start)?);
                        text.get(from..to)?;
                        text.replace_range(from..to, "\u{0}");
                    }
                    Some(text)
                };
                let (left, right) = (around(&self.a, x), around(&self.b, y));
                if left.is_none() || left != right {
                    return false;
                }
            }
            _ if i != j => return false,
            _ => {}
        }
        // A docstring stays where it is: only what runs is shared.
        let said = |t: &Text, id: NodeId| {
            let up = t.parents[id as usize];
            t.tree.lang == Lang::Python && t.tree.node(id).op == Op::Str && t.tree.node(id).kind == Kind::Literal && up != NONE && t.tree.node(up).kind == Kind::Block
        };
        // Only a comment for whoever runs Python.
        let loose = |id: NodeId, t: &Text| {
            t.tree.lang == Lang::Python && t.tree.node(id).role == Role::Type
                && matches!(n.kind, Kind::Param | Kind::Function | Kind::Let)
        };
        let kids = |t: &Text, id| t.tree.children(id).filter(|c| !loose(*c, t) && !said(t, *c) && !is_label(t, *c)).collect::<Vec<_>>();
        let (p, q) = (kids(self.a.text, x), kids(self.b.text, y));
        p.len() == q.len() && p.into_iter().zip(q).all(|(x, y)| self.node(x, y))
    }
}

/// `of` of `of text: String`: what a call says before the argument, not what the function does.
fn is_label(text: &Text, id: NodeId) -> bool {
    let up = text.parents[id as usize];
    text.tree.lang == Lang::Swift && text.tree.node(id).role == Role::Key && up != NONE && text.tree.node(up).kind == Kind::Param
}

/// A method or a field: declared by a class, not by a function.
fn held(text: &Text, id: NodeId) -> bool {
    let mut at = text.parents[id as usize];
    while at != NONE && !matches!(text.tree.node(at).kind, Kind::Function | Kind::Class) {
        at = text.parents[at as usize];
    }
    at != NONE && text.tree.node(at).kind == Kind::Class
}

/// The text these take is checked by the compiler against what follows.
fn format(lang: Lang, callee: &str) -> bool {
    match lang {
        Lang::C | Lang::Cpp => callee.contains("printf"),
        Lang::Go => callee.ends_with('f') && callee.starts_with(char::is_uppercase),
        _ => false,
    }
}

/// The same value wherever it is computed: a literal, or a name from outside.
fn constant(s: &Side, id: NodeId) -> bool {
    let tree = &s.text.tree;
    // `strlen(...)` of PHP.
    if tree.lang == Lang::Php && tree.node(id).kind == Kind::Name && s.text.source[tree.node(id).end as usize..].starts_with('(') {
        return false;
    }
    match tree.node(id).kind {
        Kind::Literal => tree.node(id).op != Op::Null,
        // In Ruby a name in lower case may be a call.
        Kind::Name => !s.bound.contains(tree.name(id)) && (tree.lang != Lang::Ruby || tree.name(id).starts_with(char::is_uppercase)),
        Kind::Member => tree.child(id, Role::Object).is_some_and(|o| constant(s, o)),
        Kind::Unary => {
            tree.node(id).op == Op::Neg && tree.child(id, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Literal)
        }
        _ => false,
    }
}
