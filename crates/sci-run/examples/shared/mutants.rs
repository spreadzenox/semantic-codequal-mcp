//! Wrong copies of a function, that no proof may take for it.
use sci_run::change::{slip, value, Change};
use sci_uast::{Kind, NodeId, Op, Role, Tree};

/// Every copy of the tree with one operator, constant or branch of `f` changed,
/// or one statement or argument less.
pub fn mutants(tree: &Tree, f: NodeId) -> Vec<(String, Tree)> {
    let mut out = Vec::new();
    let mut skip = f;
    for id in tree.subtree(f) {
        let node = *tree.node(id);
        if id < skip {
            continue;
        }
        // Messages, types and documentation change nothing by design.
        let silent = matches!(node.kind, Kind::Throw | Kind::Type | Kind::Decorator)
            || node.role == Role::Child && node.op == Op::Str
            || node.role == Role::Value && tree.nodes[f as usize..id as usize].iter().enumerate().any(|(i, n)| {
                n.kind == Kind::Assert && tree.children(f + i as NodeId).any(|c| c == id)
            });
        if silent {
            skip = id + node.size;
            continue;
        }
        let mut push = |what: String, change: Change| out.push((what, change.apply(tree)));
        for part in tree.children(id) {
            let drops = match node.kind {
                Kind::Block => tree.children(id).count() > 1 && !matches!(tree.node(part).kind, Kind::Literal | Kind::Import | Kind::Type | Kind::Let),
                Kind::Call => tree.node(part).role == Role::Arg,
                _ => false,
            };
            if drops {
                push(format!("nothing for {:?} at {}", tree.node(part).kind, tree.node(part).start), Change::Without(part));
            }
        }
        if matches!(node.kind, Kind::Binary | Kind::Assign) {
            if let Some(to) = slip(node.op) {
                push(format!("{} -> {} at {}", node.op.word(), to.word(), node.start), Change::Operator(id, to));
            }
        }
        if node.kind == Kind::Literal {
            if let Some(new) = value(tree, id) {
                push(format!("{} -> {new} at {}", tree.name(id), node.start), Change::Says(id, new));
            }
        }
        if node.kind == Kind::If {
            push(format!("branches swapped at {}", node.start), Change::Swapped(id));
        }
    }
    out
}
