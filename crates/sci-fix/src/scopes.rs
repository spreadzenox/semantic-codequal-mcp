//! Which variable a name is: the block that declares it.
use crate::view::names;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Role, NONE};
use std::collections::HashSet;

pub struct Scopes<'a> {
    text: &'a Text,
    declared: HashSet<(NodeId, &'a str)>,
}

impl<'a> Scopes<'a> {
    /// The variables of a function and of what is inside of it.
    pub fn of(text: &'a Text, outer: NodeId) -> Self {
        let tree = &text.tree;
        let mut out = Self { text, declared: HashSet::new() };
        // Without declarations, a name written in a function is of that function.
        let written = matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php);
        // Elsewhere what follows `case` is compared, not bound.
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
                out.add(id, at);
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
            let holds = match tree.node(id).kind {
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

    /// The block a declaration is written in.
    pub fn around(&self, id: NodeId) -> NodeId {
        self.scope(self.text.parents[id as usize])
    }

    /// The block that declares the variable read or written at `id`.
    pub fn holder(&self, id: NodeId) -> Option<NodeId> {
        let name = self.text.tree.name(id);
        let mut at = self.scope(id);
        while at != NONE {
            if self.declared.contains(&(at, name)) {
                return Some(at);
            }
            at = self.scope(self.text.parents[at as usize]);
        }
        None
    }
}
