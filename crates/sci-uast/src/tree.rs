use crate::flag;
use crate::{Kind, Lang, Op, Role};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write;

/// Index of an interned string; `NONE` when there is none.
pub type Sym = u32;
pub type NodeId = u32;
pub const NONE: Sym = u32::MAX;

/// Nodes are stored in preorder: the subtree of `i` is `i .. i + size`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub kind: Kind,
    pub role: Role,
    pub op: Op,
    pub flags: u16,
    pub sym: Sym,
    /// Nodes of the subtree, this one included.
    pub size: u32,
    /// Byte span in the source.
    pub start: u32,
    pub end: u32,
}

impl Node {
    pub fn is(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    pub lang: Lang,
    pub nodes: Vec<Node>,
    pub strings: Vec<String>,
    /// Topmost regions the grammar could not read, whatever the adapter did.
    pub unread: Vec<(u32, u32)>,
    /// What stopped the reading for want of fuel, empty when nothing did.
    pub limit: String,
}

/// What `Tree::check` reports; an adapter bug, never a property of the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub node: NodeId,
    pub reason: String,
}

/// How much of the file the tree really covers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub nodes: usize,
    pub opaque: usize,
    /// Regions the grammar could not read, and the source bytes they span.
    pub unread: usize,
    pub unread_bytes: usize,
}

impl Tree {
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn text(&self, sym: Sym) -> &str {
        self.strings.get(sym as usize).map_or("", String::as_str)
    }

    pub fn name(&self, id: NodeId) -> &str {
        self.text(self.node(id).sym)
    }

    /// What a file declares: the children of its root, or those of the package
    /// that Java and Kotlin open for the whole file.
    pub fn tops(&self) -> Vec<NodeId> {
        let package = |n: NodeId| matches!(self.lang, Lang::Java | Lang::Kotlin) && self.node(n).op == Op::Namespace;
        let inside = |n: NodeId| self.child(n, Role::Body).map_or(Vec::new(), |b| self.children(b).collect());
        self.children(0).flat_map(|n| if package(n) { inside(n) } else { vec![n] }).collect()
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            tree: self,
            next: id + 1,
            end: id + self.node(id).size,
        }
    }

    pub fn child(&self, id: NodeId, role: Role) -> Option<NodeId> {
        self.children(id).find(|c| self.node(*c).role == role)
    }

    pub fn with_role(&self, id: NodeId, role: Role) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(move |c| self.node(*c).role == role)
    }

    /// Every node of the subtree, `id` first.
    pub fn subtree(&self, id: NodeId) -> std::ops::Range<NodeId> {
        id..id + self.node(id).size
    }

    /// Names of what the classes and the tables written in `within` hold: called
    /// from elsewhere, they are not names of its own.
    pub fn held(&self, within: NodeId) -> Vec<&str> {
        let holds = |id: &NodeId| matches!(self.node(*id).kind, Kind::Class | Kind::Map | Kind::Composite);
        let inside = |id: NodeId| self.children(id).chain(self.with_role(id, Role::Body).flat_map(|b| self.children(b)));
        let named = |id: NodeId| match self.node(id).kind {
            Kind::Function => vec![self.name(id)],
            Kind::Let | Kind::Assign => self.with_role(id, Role::Target).map(|t| self.name(t)).collect(),
            Kind::Entry => self.with_role(id, Role::Value).filter(|v| self.node(*v).kind == Kind::Function).map(|v| self.name(v)).collect(),
            _ => Vec::new(),
        };
        let given = self.with_role(within, Role::Param).filter(|p| self.node(*p).is(flag::HELD)).map(|p| self.name(p));
        self.subtree(within).filter(holds).flat_map(inside).flat_map(named).chain(given).collect()
    }

    pub fn functions(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..self.nodes.len() as NodeId).filter(|id| self.node(*id).kind == Kind::Function)
    }

    /// Parent of every node, `NONE` for the root.
    pub fn parents(&self) -> Vec<NodeId> {
        let mut out = vec![NONE; self.nodes.len()];
        for id in 0..self.nodes.len() as NodeId {
            for child in self.children(id) {
                out[child as usize] = id;
            }
        }
        out
    }

    pub fn coverage(&self) -> Coverage {
        Coverage {
            nodes: self.nodes.len(),
            opaque: self
                .nodes
                .iter()
                .filter(|n| n.kind == Kind::Opaque)
                .count(),
            unread: self.unread.len(),
            unread_bytes: self.unread.iter().map(|(a, b)| (b - a) as usize).sum(),
        }
    }

    /// Every place inside `source` and between two characters: a grammar may stop
    /// inside one, and what reads the text of a node would stop there.
    pub fn fit(&mut self, source: &str) {
        let end = source.len() as u32;
        let whole = |at: &mut u32| {
            *at = (*at).min(end);
            while !source.is_char_boundary(*at as usize) {
                *at -= 1;
            }
        };
        for node in &mut self.nodes {
            whole(&mut node.start);
            whole(&mut node.end);
        }
        for (from, to) in &mut self.unread {
            whole(from);
            whole(to);
        }
    }

    /// The contract of an adapter: preorder sizes, spans inside the parent's
    /// file, required children present, names where a kind needs one.
    pub fn check(&self) -> Result<(), Vec<Fault>> {
        let mut faults = Vec::new();
        let mut fault = |node: usize, reason: String| {
            faults.push(Fault {
                node: node as NodeId,
                reason,
            })
        };
        if self.nodes.is_empty() || self.nodes[0].kind != Kind::Module {
            fault(0, "the root must be a module".into());
        } else if self.nodes[0].size as usize != self.nodes.len() {
            fault(0, "the module must hold every node".into());
        }
        for (i, node) in self.nodes.iter().enumerate() {
            let end = i + node.size as usize;
            if node.size == 0 || end > self.nodes.len() {
                fault(i, "subtree out of bounds".into());
                break;
            }
            if node.start > node.end {
                fault(i, "span ends before it starts".into());
            }
            if node.sym != NONE && node.sym as usize >= self.strings.len() {
                fault(i, "dangling symbol".into());
            }
            let roles: Vec<Role> = self
                .children(i as NodeId)
                .map(|c| self.node(c).role)
                .collect();
            for role in required(node.kind) {
                if !roles.contains(role) {
                    fault(i, format!("{} lacks its {}", node.kind.word(), role.word()));
                }
            }
            for role in roles {
                if !allowed(node.kind).contains(&role) {
                    fault(
                        i,
                        format!("{} has no role {:?}", node.kind.word(), role),
                    );
                }
            }
            if named(node.kind) && node.sym == NONE {
                fault(i, format!("{} has no name", node.kind.word()));
            }
        }
        if faults.is_empty() {
            Ok(())
        } else {
            Err(faults)
        }
    }

    /// One readable line per subtree: `(if cond:(name x) then:(block))`.
    pub fn dump(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.write(id, &mut out);
        out
    }

    fn write(&self, id: NodeId, out: &mut String) {
        let node = self.node(id);
        if !node.role.word().is_empty() {
            let _ = write!(out, "{}:", node.role.word());
        }
        let _ = write!(out, "({}", node.kind.word());
        if node.op != Op::None {
            let _ = write!(out, " {}", node.op.word());
        }
        if node.sym != NONE {
            let _ = write!(out, " {:?}", self.text(node.sym));
        }
        for child in self.children(id) {
            out.push(' ');
            self.write(child, out);
        }
        out.push(')');
    }
}

fn named(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Class
            | Kind::Import
            | Kind::ImportName
            | Kind::Name
            | Kind::Literal
            | Kind::NamedArg
            | Kind::Member
            | Kind::Type
            | Kind::Goto
            | Kind::Label
            | Kind::Opaque
    )
}

fn required(kind: Kind) -> &'static [Role] {
    use Role::*;
    match kind {
        Kind::Let | Kind::Assign => &[Target],
        Kind::If => &[Cond, Then],
        Kind::Loop | Kind::Try | Kind::With | Kind::Case | Kind::Catch => &[Body],
        Kind::Item
        | Kind::YieldFrom
        | Kind::Defer
        | Kind::Spawn
        | Kind::NamedArg
        | Kind::Unary
        | Kind::Spread
        | Kind::Entry
        | Kind::Delete => &[Value],
        Kind::Comp => &[Value],
        Kind::Assert => &[Cond],
        Kind::Call | Kind::Decorator => &[Callee],
        Kind::Index => &[Object],
        Kind::Binary => &[Left, Right],
        Kind::Cast => &[Type, Value],
        _ => &[],
    }
}

fn allowed(kind: Kind) -> &'static [Role] {
    use Role::*;
    match kind {
        Kind::Function => &[Decorator, TypeParam, Param, Type, Body],
        Kind::Class => &[Decorator, TypeParam, Base, Body, Type],
        Kind::Param => &[Decorator, Key, Type, Default, Pattern],
        Kind::ImportName => &[Target],
        Kind::Let => &[Target, TypeParam, Type, Value, Decorator],
        Kind::Assign => &[Target, Value],
        Kind::If => &[Cond, Then, Else],
        Kind::Loop => &[Type, Init, Cond, Step, Target, Iter, Body, Else],
        Kind::Switch => &[Subject, Case],
        Kind::Case => &[Pattern, Guard, Body],
        Kind::Try => &[Body, Catch, Else, Finally],
        Kind::Catch => &[Type, Target, Guard, Body],
        Kind::With => &[Item, Body],
        Kind::Item => &[Type, Value, Target],
        Kind::Return
        | Kind::Throw
        | Kind::Yield
        | Kind::YieldFrom
        | Kind::Defer
        | Kind::Spawn
        | Kind::Delete
        | Kind::NamedArg
        | Kind::Unary
        | Kind::Spread
        | Kind::Break
        | Kind::Continue => &[Value],
        Kind::Label => &[Body],
        Kind::Assert => &[Cond, Value],
        Kind::Template => &[Part],
        Kind::Call | Kind::Decorator => &[Callee, Arg, Type],
        Kind::Member => &[Object, Type],
        Kind::Index => &[Object, Index],
        Kind::Slice => &[Lo, Hi, Step],
        Kind::Range => &[Lo, Hi, Step],
        Kind::Binary => &[Left, Right],
        Kind::Entry => &[Key, Value],
        Kind::Composite => &[Type, Child],
        Kind::Comp => &[Value, Key, Child],
        Kind::Clause => &[Type, Target, Iter, Guard],
        Kind::Cast => &[Type, Value],
        Kind::Name
        | Kind::This
        | Kind::Super
        | Kind::Literal
        | Kind::Goto => &[],
        Kind::Module
        | Kind::Import
        | Kind::Block
        | Kind::ScopeDecl
        | Kind::List
        | Kind::Tuple
        | Kind::Set
        | Kind::Map
        | Kind::Type
        | Kind::Opaque
        | Kind::Unread => &[Child],
    }
}

pub struct Children<'a> {
    tree: &'a Tree,
    next: NodeId,
    end: NodeId,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        (self.next < self.end).then(|| {
            let id = self.next;
            self.next += self.tree.node(id).size.max(1);
            id
        })
    }
}

/// Writes a tree in preorder: `open`, children, `close`.
pub struct Builder {
    tree: Tree,
    stack: Vec<NodeId>,
    known: HashMap<String, Sym>,
}

impl Builder {
    pub fn new(lang: Lang, source: &str) -> Self {
        let mut out = Self {
            tree: Tree {
                lang,
                nodes: Vec::with_capacity(source.len() / 6),
                strings: Vec::new(),
                unread: Vec::new(),
                limit: String::new(),
            },
            stack: Vec::new(),
            known: HashMap::new(),
        };
        out.open(Kind::Module, Role::Child, 0, source.len());
        out
    }

    pub fn sym(&mut self, text: &str) -> Sym {
        if let Some(sym) = self.known.get(text) {
            return *sym;
        }
        let sym = self.tree.strings.len() as Sym;
        self.tree.strings.push(text.to_owned());
        self.known.insert(text.to_owned(), sym);
        sym
    }

    /// Open a node; every node opened until the matching `close` is its child.
    pub fn open(&mut self, kind: Kind, role: Role, start: usize, end: usize) -> NodeId {
        let id = self.tree.nodes.len() as NodeId;
        self.tree.nodes.push(Node {
            kind,
            role,
            op: Op::None,
            flags: 0,
            sym: NONE,
            size: 1,
            start: start as u32,
            end: end as u32,
        });
        self.stack.push(id);
        id
    }

    /// What the kind of the node cannot do without, and the text does not say, is
    /// written `Unread`: half a file being typed has many `a == `.
    pub fn close(&mut self) {
        let id = self.stack.pop().expect("close without open");
        self.tree.nodes[id as usize].size = self.tree.nodes.len() as u32 - id;
        let node = *self.tree.node(id);
        for role in required(node.kind) {
            if self.tree.with_role(id, *role).next().is_none() {
                self.open(Kind::Unread, *role, node.end as usize, node.end as usize);
                self.close();
            }
        }
        self.tree.nodes[id as usize].size = self.tree.nodes.len() as u32 - id;
    }

    /// Edit a node already opened, closed or not.
    pub fn edit(&mut self, id: NodeId) -> &mut Node {
        &mut self.tree.nodes[id as usize]
    }

    pub fn leaf(&mut self, kind: Kind, role: Role, start: usize, end: usize, text: &str) -> NodeId {
        let id = self.open(kind, role, start, end);
        let sym = self.sym(text);
        self.edit(id).sym = sym;
        self.close();
        id
    }

    pub fn unread(&mut self, start: usize, end: usize) {
        self.tree.unread.push((start as u32, end as u32));
    }

    /// Reading stopped for want of fuel: what the limit was.
    pub fn set_limit(&mut self, limit: String) {
        self.tree.limit = limit;
    }

    pub fn finish(mut self) -> Tree {
        while !self.stack.is_empty() {
            self.close();
        }
        self.tree
    }
}
