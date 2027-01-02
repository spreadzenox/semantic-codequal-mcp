//! Elementary changes to a function. Two functions that differ are only shown
//! to do the same if a change to what differs would have been seen.
use sci_uast::{Kind, Lang, NodeId, Op, Role, Tree, NONE};

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A node and what it holds, left out.
    Without(NodeId),
    /// A node replaced by a part of it.
    Only(NodeId, NodeId),
    Operator(NodeId, Op),
    /// Another name, value or text.
    Says(NodeId, String),
    /// What an `if` does, done otherwise.
    Swapped(NodeId),
}

impl Change {
    /// Is it another text, or a value less given to a function?
    pub fn is_message(&self, tree: &Tree) -> bool {
        match self {
            Change::Says(id, _) => matches!(tree.node(*id).kind, Kind::Literal | Kind::Template),
            Change::Without(id) => tree.node(*id).role == Role::Arg,
            _ => false,
        }
    }

    pub fn apply(&self, tree: &Tree) -> Tree {
        let mut out = tree.clone();
        let mut put = |id: NodeId, kept: std::ops::Range<NodeId>| {
            let whole = *tree.node(id);
            let mut nodes = tree.nodes[kept.start as usize..kept.end as usize].to_vec();
            if let Some(first) = nodes.first_mut() {
                first.role = whole.role;
                if first.kind != Kind::Template {
                    (first.start, first.end) = (whole.start, whole.end);
                }
            }
            let less = whole.size - nodes.len() as u32;
            let above = out.nodes[..id as usize].iter_mut().enumerate().filter(|(i, n)| *i as u32 + n.size > id);
            above.for_each(|(_, n)| n.size -= less);
            out.nodes.splice(id as usize..(id + whole.size) as usize, nodes);
        };
        match self {
            Change::Without(id) => put(*id, *id..*id),
            Change::Only(id, part) => put(*id, tree.subtree(*part)),
            Change::Operator(id, op) => out.nodes[*id as usize].op = *op,
            Change::Says(id, text) => {
                out.strings.push(text.clone());
                out.nodes[*id as usize].sym = out.strings.len() as u32 - 1;
            }
            Change::Swapped(id) => {
                for c in tree.children(*id) {
                    let node = &mut out.nodes[c as usize];
                    node.role = match node.role {
                        Role::Then => Role::Else,
                        Role::Else => Role::Then,
                        role => role,
                    };
                }
            }
        }
        out
    }
}

/// The operator a slip would have written instead.
pub fn slip(op: Op) -> Option<Op> {
    Some(match op {
        Op::Add => Op::Sub,
        Op::Sub => Op::Add,
        Op::Mul => Op::Add,
        Op::Div | Op::IntDiv => Op::Mul,
        Op::Mod => Op::Add,
        Op::Eq => Op::Ne,
        Op::Ne => Op::Eq,
        Op::Lt => Op::Le,
        Op::Le => Op::Lt,
        Op::Gt => Op::Ge,
        Op::Ge => Op::Gt,
        Op::Is => Op::IsNot,
        Op::IsNot => Op::Is,
        Op::In => Op::NotIn,
        Op::NotIn => Op::In,
        Op::And => Op::Or,
        Op::Or => Op::And,
        Op::BitAnd => Op::BitOr,
        Op::BitOr => Op::BitAnd,
        _ => return None,
    })
}

/// Another value for a literal.
pub fn value(tree: &Tree, id: NodeId) -> Option<String> {
    let text = tree.name(id);
    match tree.node(id).op {
        Op::Int => text.parse::<i64>().ok()?.checked_add(1).map(|n| n.to_string()),
        Op::Bool => Some(if text == "True" { "False" } else { "True" }.to_owned()),
        Op::Str => longer(text),
        _ => None,
    }
}

/// One letter more before the quote that ends a text.
fn longer(text: &str) -> Option<String> {
    let (last, _) = text.char_indices().last().filter(|(at, _)| *at > 0)?;
    Some(format!("{}x{}", &text[..last], &text[last..]))
}

/// Calls that give back what they are given, in languages where the compiler
/// keeps a copy from being mistaken for the original.
fn neutral(tree: &Tree, name: &str) -> bool {
    match tree.lang {
        Lang::Rust => matches!(name, "clone" | "cloned" | "copied" | "to_owned" | "to_string" | "to_vec" | "into" | "from" | "as_ref" | "as_mut" | "as_str" | "borrow" | "new"),
        Lang::Cpp => matches!(name, "move" | "forward"),
        _ => false,
    }
}

/// A call replaced by what it is made on, or by what it is given first.
fn given_back(tree: &Tree, call: NodeId) -> Option<Change> {
    let callee = tree.child(call, Role::Callee)?;
    let object = Some(callee).filter(|c| tree.node(*c).kind == Kind::Member).and_then(|c| tree.child(c, Role::Object));
    let first = tree.child(call, Role::Arg);
    let given = first.and_then(|a| if tree.node(a).kind == Kind::NamedArg { tree.child(a, Role::Value) } else { Some(a) });
    object.or(given).filter(|_| !neutral(tree, tree.name(callee))).map(|part| Change::Only(call, part))
}

/// The elementary changes to parts of the function `f`: a node, and whether
/// all it holds is meant.
pub fn changes(tree: &Tree, f: NodeId, parts: &[(NodeId, bool)]) -> Vec<Change> {
    let mut up = vec![f; tree.node(f).size as usize];
    for id in tree.subtree(f) {
        tree.children(id).for_each(|c| up[(c - f) as usize] = id);
    }
    // Types say nothing at run time, and what an error says is left aside.
    let silent = |id: NodeId| matches!(tree.node(id).kind, Kind::Type | Kind::Decorator | Kind::Assert | Kind::Throw);
    let above = |id: &NodeId| Some(up[(id - f) as usize]).filter(|_| *id != f);
    let mut out = Vec::new();
    for (root, whole) in parts.iter().filter(|(id, _)| !std::iter::successors(above(id), above).any(silent)) {
        let holder = up[(root - f) as usize];
        // Another function called on the same thing: neither may do nothing.
        if tree.node(*root).role == Role::Callee && !matches!(tree.node(up[(holder - f) as usize]).kind, Kind::Block | Kind::Module) {
            out.extend(given_back(tree, holder));
        }
        let mut next = *root;
        while next < root + if *whole { tree.node(*root).size } else { 1 } {
            let id = next;
            let node = tree.node(id);
            next = if silent(id) { id + node.size } else { id + 1 };
            elementary(tree, id, tree.node(up[(id - f) as usize]).kind, *whole && id == *root, *whole, &mut out);
        }
    }
    out
}

/// `alone`: the node is in one of the two functions only.
fn elementary(tree: &Tree, id: NodeId, above: Kind, alone: bool, whole: bool, out: &mut Vec<Change>) {
    let node = tree.node(id);
    let statement = matches!(above, Kind::Block | Kind::Module);
    let says_nothing = matches!(node.kind, Kind::Literal | Kind::Import | Kind::Type | Kind::ScopeDecl | Kind::Function | Kind::Assert)
        || node.kind == Kind::Let && tree.child(id, Role::Value).is_none();
    let spare = above == Kind::Call && node.role == Role::Arg || matches!(node.role, Role::Guard | Role::Lo | Role::Hi | Role::Step | Role::Else | Role::Finally);
    if whole && statement && !says_nothing || alone && spare {
        out.push(Change::Without(id));
    }
    match node.kind {
        Kind::Call if !statement && whole => out.extend(given_back(tree, id)),
        Kind::Unary if whole && !matches!(node.op, Op::Ref | Op::RefMut | Op::Deref | Op::Pos | Op::NonNull | Op::None) => {
            out.extend(tree.child(id, Role::Value).map(|v| Change::Only(id, v)));
        }
        // `[...xs]`
        Kind::List if whole && tree.children(id).count() == 1 => {
            let only = tree.children(id).next().filter(|c| tree.node(*c).kind == Kind::Spread).and_then(|c| tree.child(c, Role::Value));
            out.extend(only.map(|v| Change::Only(id, v)));
        }
        Kind::Binary | Kind::Assign => {
            out.extend(slip(node.op).map(|op| Change::Operator(id, op)));
            if node.kind == Kind::Binary && !node.op.compares() && node.op != Op::InstanceOf {
                // `if let a = b, a.c`: nobody forgets the first half, it would not compile.
                let binds = |side: NodeId| tree.lang == Lang::Swift && tree.subtree(id).any(|n| tree.node(n).kind == Kind::Let && !tree.subtree(side).contains(&n));
                out.extend([Role::Left, Role::Right].iter().filter_map(|r| tree.child(id, *r)).filter(|side| !binds(*side)).map(|side| Change::Only(id, side)));
            }
        }
        Kind::Literal if !statement => out.extend(value(tree, id).map(|v| Change::Says(id, v))),
        Kind::Template => out.extend(longer(tree.name(id)).map(|t| Change::Says(id, t))),
        // `if let a = a`: without it, `a` is the same value.
        Kind::Name if tree.lang == Lang::Swift && above == Kind::Let && node.role == Role::Target && tree.nodes.get(id as usize + 1).is_some_and(|v| (v.kind, v.role, v.sym) == (Kind::Name, Role::Value, node.sym)) => {}
        Kind::Name | Kind::Member | Kind::Entry | Kind::NamedArg if node.sym != NONE => out.push(Change::Says(id, format!("{}_other", tree.name(id)))),
        Kind::If if whole => out.push(Change::Swapped(id)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_tree_is_a_tree() {
        let tree = sci_langs::read("a.py", "def f(s, n):\n    x = s.strip()\n    if n > 1 and x:\n        use(x, n + 2)\n    else:\n        n = 0\n    return x\n").expect("python");
        let f = tree.functions().next().expect("a function");
        let body = tree.child(f, Role::Body).expect("a body");
        let all = changes(&tree, f, &[(body, true)]);
        for change in &all {
            assert_eq!(change.apply(&tree).check(), Ok(()), "{change:?}");
        }
        let said: Vec<String> = all.iter().map(|c| c.apply(&tree)).map(|t| t.dump(t.child(f, Role::Body).expect("a body"))).collect();
        for wanted in ["(assign target:(name \"x\") value:(name \"s\"))", "(binary >= left", "(binary or left", "literal int \"3\"", "\"n_other\""] {
            assert!(said.iter().any(|s| s.contains(wanted)), "{wanted}: {said:#?}");
        }
    }
}
