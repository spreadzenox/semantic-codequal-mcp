//! Which variable a name is: the block that declares it.
use crate::view::names;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Role, NONE};
use std::collections::{HashMap, HashSet};

pub struct Scopes<'a> {
    text: &'a Text,
    declared: HashSet<(NodeId, &'a str)>,
    /// The declaration that a variable begins with, where its own value cannot be read.
    first: HashMap<(NodeId, &'a str), NodeId>,
}

/// `guard let a = b else { … }`, `let Some(a) = b else { … }`: what follows sees it.
pub fn guards(text: &Text, id: NodeId) -> bool {
    let word = match text.tree.lang {
        Lang::Swift => "guard",
        Lang::Rust => "let ",
        _ => return false,
    };
    text.tree.node(id).kind == Kind::If && text.source[text.tree.node(id).start as usize..].starts_with(word)
}

impl<'a> Scopes<'a> {
    /// The variables of a function and of what is inside of it.
    pub fn of(text: &'a Text, outer: NodeId) -> Self {
        let tree = &text.tree;
        let mut out = Self { text, declared: HashSet::new(), first: HashMap::new() };
        // Without declarations, a name written in a function is of that function.
        let written = matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php);
        // Elsewhere what follows `case` is compared, or says itself what it binds (Swift, `let`).
        let binds = matches!(tree.lang, Lang::Python | Lang::Rust | Lang::CSharp);
        for id in tree.subtree(outer) {
            let n = tree.node(id);
            let above = if id == outer { NONE } else { text.parents[id as usize] };
            let up = if above == NONE { Kind::Module } else { tree.node(above).kind };
            match n.kind {
                Kind::Param => {
                    let at = out.scope(above);
                    out.declared.insert((at, tree.name(id)));
                    out.add(id, at);
                }
                Kind::Function | Kind::Class if above != NONE && !tree.name(id).is_empty() => {
                    let at = out.scope(above);
                    out.declared.insert((at, tree.name(id)));
                }
                _ => {}
            }
            let target = n.role == Role::Target && (up != Kind::Assign || written) || binds && n.role == Role::Pattern && up == Kind::Case;
            if target {
                let mut at = out.scope(above);
                if written && tree.lang == Lang::Ruby {
                    // A block sees the variables around it.
                    let mut next = at;
                    while next != outer && next != NONE {
                        next = out.scope(text.parents[next as usize]);
                        if names(text, id).iter().any(|t| out.declared.contains(&(next, tree.name(*t)))) {
                            at = next;
                        }
                    }
                }
                // `var key = key`: the value is what is around.
                if up == Kind::Let && matches!(tree.lang, Lang::Swift | Lang::Rust | Lang::Go | Lang::Kotlin) {
                    for t in names(text, id) {
                        if !out.declared.contains(&(at, tree.name(t))) {
                            out.first.insert((at, tree.name(t)), above);
                        }
                    }
                }
                out.add(id, at);
            }
        }
        if tree.lang == Lang::Php {
            // `use ($site)`: what a closure is given, and what a call fills, nothing else declares.
            let given = |id: &NodeId| tree.node(*id).kind == Kind::Name && text.source[tree.node(*id).start as usize..].starts_with('$') && tree.name(*id) != "this";
            for id in tree.subtree(outer).filter(given).collect::<Vec<_>>() {
                if out.holder(id).is_none() {
                    out.declared.insert((out.scope(id), tree.name(id)));
                }
            }
        }
        out
    }

    fn add(&mut self, target: NodeId, at: NodeId) {
        for t in names(self.text, target) {
            self.declared.insert((at, self.text.tree.name(t)));
        }
    }

    /// The nearest place at or above `id` that holds variables.
    fn scope(&self, mut id: NodeId) -> NodeId {
        let tree = &self.text.tree;
        let whole = matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php);
        while id != NONE {
            let guard = guards(self.text, id) || self.leaks(id);
            let holds = match tree.node(id).kind {
                _ if guard => false,
                Kind::Function | Kind::Comp | Kind::Module => true,
                Kind::Block | Kind::If | Kind::Loop | Kind::Switch | Kind::Case | Kind::Catch | Kind::With => !whole,
                _ => false,
            };
            if holds {
                break;
            }
            id = self.text.parents[id as usize];
        }
        id
    }

    /// `if (x is not Shop shop) return;`: what follows sees `shop`.
    fn leaks(&self, id: NodeId) -> bool {
        let n = self.text.tree.node(id);
        let head = || self.text.source[n.start as usize..].split(['{', ';', '\n']).next().unwrap_or("");
        n.kind == Kind::If && match self.text.tree.lang {
            Lang::CSharp => true,
            // There two of them may have one name, unless it is asked the other way round.
            Lang::Java => head().contains("!(") && head().contains(" instanceof "),
            _ => false,
        }
    }

    /// The block a declaration is written in.
    pub fn around(&self, id: NodeId) -> NodeId {
        self.scope(self.text.parents[id as usize])
    }

    /// Is `id` in the value of this declaration?
    fn valued(&self, of: NodeId, id: NodeId) -> bool {
        let tree = &self.text.tree;
        tree.with_role(of, Role::Value).any(|v| tree.subtree(v).contains(&id))
    }

    /// The block that declares the variable read or written at `id`.
    pub fn holder(&self, id: NodeId) -> Option<NodeId> {
        let name = self.text.tree.name(id);
        let mut at = self.scope(id);
        while at != NONE {
            if self.declared.contains(&(at, name)) && !self.first.get(&(at, name)).is_some_and(|l| self.valued(*l, id)) {
                return Some(at);
            }
            at = self.scope(self.text.parents[at as usize]);
        }
        None
    }
}
