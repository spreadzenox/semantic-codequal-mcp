//! Statements that may leave the function around them, or go on to the next turn
//! of its loop: `if (!shop) return`. The function made of them says that it left
//! by giving nothing, and each place leaves by itself.
use crate::extract::Run;
use crate::view::slice;
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};

/// What a run gives when it gives something: how who called it knows.
#[derive(Clone, Copy, PartialEq)]
pub enum Sure {
    /// Never empty, zero or nothing.
    Full,
    /// Never nothing.
    There,
}

/// Where the run leaves, when it always does it the same way, with nothing or a
/// plain value, and may also go on.
pub fn exits(r: &Run) -> Option<Vec<NodeId>> {
    let tree = &r.text.tree;
    if !matches!(tree.lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) {
        return None;
    }
    let out: Vec<NodeId> = r.all().filter(|id| leaves(r, *id)).collect();
    let first = *out.first()?;
    let plain = |id: NodeId| tree.subtree(id).skip(1).all(|n| match tree.node(n).kind {
        Kind::Literal | Kind::List | Kind::Map | Kind::Entry | Kind::Composite | Kind::Tuple => true,
        Kind::Name => matches!(tree.name(n), "None" | "True" | "False" | "undefined"),
        _ => false,
    });
    let one = out.iter().all(|id| said(r, *id) == said(r, first) && plain(*id));
    (one && !out.contains(r.nodes.last()?)).then_some(out)
}

/// Does it leave the function around the run, or the turn of the loop around it?
pub fn leaves(r: &Run, id: NodeId) -> bool {
    let kind = r.text.tree.node(id).kind;
    r.outside_function(id) && (kind == Kind::Return || kind == Kind::Continue && turn(r, id))
}

/// The statement, without what ends it.
pub fn said<'a>(r: &Run<'a>, exit: NodeId) -> &'a str {
    slice(r.text, exit).trim_end_matches(';').trim_end()
}

/// Does nothing of its function come after the run, whichever way it is reached?
pub fn last(r: &Run, function: NodeId) -> bool {
    let tree = &r.text.tree;
    let mut at = r.nodes[r.nodes.len() - 1];
    while at != function {
        let up = r.text.parents[at as usize];
        let fine = up != NONE && match tree.node(up).kind {
            Kind::Block => tree.children(up).last() == Some(at),
            Kind::If => tree.node(at).role != Role::Cond,
            // Its `else` follows what went well.
            Kind::Try => tree.node(at).role == Role::Catch || tree.child(up, Role::Else).is_none(),
            Kind::Catch => true,
            Kind::Function => up == function,
            _ => false,
        };
        if !fine {
            return false;
        }
        at = up;
    }
    true
}

/// Is it for the loop around the run, not for one inside of it?
fn turn(r: &Run, id: NodeId) -> bool {
    let mut at = r.text.parents[id as usize];
    while at != NONE && r.text.tree.node(at).kind != Kind::Loop {
        if r.nodes.contains(&at) {
            return true;
        }
        at = r.text.parents[at as usize];
    }
    false
}

/// Calls that always give something.
const GIVE: &[&str] = &[
    "int", "str", "float", "bool", "len", "list", "dict", "set", "tuple", "sorted", "bytes", "abs", "round", "read", "read_text", "read_bytes", "readFileSync", "strip", "split",
    "join", "replace", "lower", "upper", "encode", "decode", "String", "Number", "Boolean", "map", "filter", "slice", "trim", "keys", "entries", "values", "fromEntries",
    "toLowerCase", "toUpperCase", "createElement", "stringify", "toString", "dumps", "urlparse", "parse_qs",
];

/// Whether the value is there when the run goes on to its end.
pub fn sure(r: &Run, name: &str, exits: &[NodeId]) -> Option<Sure> {
    let (tree, parents) = (&r.text.tree, &r.text.parents);
    let sets: Vec<NodeId> = r.all().filter(|id| {
        // `let found;` gives nothing yet.
        let sets = tree.node(*id).kind == Kind::Assign || tree.node(*id).kind == Kind::Let && tree.child(*id, Role::Value).is_some();
        sets && tree.with_role(*id, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name)
    }).collect();
    let last = *sets.last()?;
    // Asked about after it is set, by a condition that leaves.
    let mut found = None;
    for id in r.nodes.iter().copied().filter(|n| *n > last && tree.node(*n).kind == Kind::If && tree.child(*n, Role::Else).is_none()) {
        let Some(then) = tree.child(id, Role::Then) else { continue };
        let leaves = exits.contains(&then) || tree.children(then).last().is_some_and(|l| exits.contains(&l));
        let Some(asked) = tree.child(id, Role::Cond).filter(|_| leaves) else { continue };
        let asked = slice(r.text, asked).split_whitespace().collect::<Vec<_>>().join(" ");
        let asked = if asked.starts_with('(') && asked.ends_with(')') { &asked[1..asked.len() - 1] } else { &asked };
        // Within an `and` it is not enough.
        if asked.contains(" and ") || asked.contains("&&") {
            continue;
        }
        for part in asked.split(" or ").flat_map(|p| p.split("||")).map(str::trim) {
            if part == format!("not {name}") || part == format!("!{name}") {
                return Some(Sure::Full);
            }
            if [" is None", " == null", " === null", " == None"].iter().any(|e| part.strip_prefix(name) == Some(e)) || part.starts_with(&format!("not isinstance({name},")) {
                found = Some(Sure::There);
            }
        }
    }
    let there = |set: &NodeId| {
        let node = tree.node(*set);
        let whole = tree.with_role(*set, Role::Target).all(|t| tree.node(t).kind == Kind::Name);
        whole && (node.op != Op::None || tree.child(*set, Role::Value).is_some_and(|v| given(r, v)))
    };
    // Set in every case: by a statement of the run itself, or in each part of a `try`.
    let always = sets.iter().any(|s| r.nodes.contains(s) || r.nodes.contains(&parents[parents[*s as usize] as usize]) && tree.node(parents[parents[*s as usize] as usize]).kind == Kind::Try);
    found.or((always && sets.iter().all(there)).then_some(Sure::There))
}

/// Nothing reads it where the next turn of the loop, or what follows it, would
/// find what the run left there.
pub fn forgotten(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let mut around = r.text.parents[r.nodes[0] as usize];
    while around != NONE && tree.node(around).kind != Kind::Loop {
        around = r.text.parents[around as usize];
    }
    around != NONE && tree.subtree(function).filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name).all(|id| id >= r.nodes[0] && tree.subtree(around).contains(&id))
}

fn given(r: &Run, v: NodeId) -> bool {
    let tree = &r.text.tree;
    let n = tree.node(v);
    match n.kind {
        Kind::Literal => n.op != Op::Null && !matches!(slice(r.text, v), "null" | "None" | "undefined"),
        Kind::Template | Kind::List | Kind::Map | Kind::Set | Kind::Tuple | Kind::Comp | Kind::Composite => true,
        Kind::Binary if matches!(n.op, Op::Or | Op::Nullish) => tree.child(v, Role::Right).is_some_and(|v| given(r, v)),
        Kind::Binary => !matches!(n.op, Op::And),
        Kind::Call => tree.child(v, Role::Callee).is_some_and(|c| GIVE.contains(&tree.name(c))) || slice(r.text, v).starts_with("new "),
        _ => false,
    }
}
