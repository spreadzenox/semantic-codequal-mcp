//! A few lines laid on a small function, statement by statement: what is left over on either side, and what
//! the function would have to be given that it does not take. To be alike is not to be a call: see `bench/v5/helpers/RULE.md`.
use sci_uast::{flag, Kind, NodeId, Op, Role, Tree};
use std::collections::{HashMap, HashSet};

/// What two statements must share of what they say to be the same one.
const SAME: f32 = 0.5;
/// How deep a name is replaced by what was put in it.
const DEEP: usize = 3;

/// One of the two codes.
pub struct Code<'a> {
    tree: &'a Tree,
    local: &'a HashSet<&'a str>,
    /// What stands for any expression: the parameters, for the function.
    given: HashSet<&'a str>,
    said: Vec<NodeId>,
    /// Names that are given a value once: the value, and the statement.
    made: HashMap<&'a str, (NodeId, usize)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Laid {
    /// Of 1, what the function says and the lines do not; then the contrary.
    pub left_there: f32,
    pub left_here: f32,
    /// Statements left that do something: a call, a throw, a change of what is not their own.
    pub acts_there: u32,
    pub acts_here: u32,
    pub statements_here: u32,
    /// The same but for a name, a member or a constant that is no parameter.
    pub otherwise: u32,
    /// Of those, another constant, `*` for `+` or `rstrip` for `lstrip`: a call would give something else.
    pub values: u32,
    /// One name of the function that would be two things.
    pub torn: u32,
    /// Parameters that the lines give, of 1.
    pub bound: f32,
    /// The object of a method is given by the lines, and is not their own.
    pub object: bool,
    /// Names read after the lines that the function would have to give back.
    pub gives: u32,
}

/// The largest blocks of a node, itself aside.
fn blocks(tree: &Tree, node: NodeId, out: &mut Vec<NodeId>) {
    for n in tree.children(node) {
        if tree.node(n).kind == Kind::Block { out.push(n) } else { blocks(tree, n, out) }
    }
}

/// Every statement, those inside another after it. One that only leaves says nothing.
fn flat(tree: &Tree, nodes: &[NodeId], out: &mut Vec<NodeId>) {
    for n in nodes {
        let node = tree.node(*n);
        if node.kind == Kind::Block {
            flat(tree, &tree.children(*n).collect::<Vec<_>>(), out);
            continue;
        }
        if !(matches!(node.kind, Kind::Return | Kind::Break | Kind::Continue) && node.size == 1) {
            out.push(*n);
        }
        let mut within = Vec::new();
        blocks(tree, *n, &mut within);
        flat(tree, &within, out);
    }
}

/// Nodes of a statement, those of its blocks and written types aside.
fn size(tree: &Tree, n: NodeId) -> u32 {
    1 + parts(tree, n).map(|c| size(tree, c)).sum::<u32>()
}

fn parts(tree: &Tree, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    tree.children(n).filter(|c| !matches!(tree.node(*c).kind, Kind::Block | Kind::Type | Kind::Decorator) && tree.node(*c).role != Role::Type)
}

/// `(a)`, `a as T`, `a!`: `a`.
fn bare(tree: &Tree, n: NodeId) -> NodeId {
    let node = tree.node(n);
    let inside = matches!(node.kind, Kind::Cast) || node.kind == Kind::Unary && matches!(node.op, Op::NonNull | Op::Ref | Op::RefMut | Op::Deref) || node.kind == Kind::Tuple && parts(tree, n).count() == 1;
    match parts(tree, n).last() {
        Some(c) if inside => bare(tree, c),
        _ => n,
    }
}

/// The value that a statement gives or puts in one name.
fn value(tree: &Tree, n: NodeId) -> Option<NodeId> {
    let node = tree.node(n);
    let one = |r: Role| { let mut all = tree.with_role(n, r); all.next().filter(|_| all.next().is_none()) };
    match node.kind {
        Kind::Return => one(Role::Value),
        Kind::Let => one(Role::Value).filter(|_| one(Role::Target).is_some()),
        Kind::Assign if node.op == Op::None => one(Role::Value).filter(|_| one(Role::Target).is_some()),
        _ => None,
    }
}

impl<'a> Code<'a> {
    /// `nodes`: the statements. `function`: of a whole function, whose parameters stand for anything.
    pub fn new(tree: &'a Tree, nodes: &[NodeId], local: &'a HashSet<&'a str>, function: Option<NodeId>) -> Self {
        let mut said = Vec::new();
        flat(tree, nodes, &mut said);
        let given = function.into_iter().flat_map(|f| tree.with_role(f, Role::Param)).flat_map(|p| tree.subtree(p)).filter(|n| matches!(tree.node(*n).kind, Kind::Param | Kind::Name) && tree.node(*n).role != Role::Default).map(|n| tree.name(n)).filter(|n| !n.is_empty()).collect();
        let (mut made, mut times): (HashMap<&str, (NodeId, usize)>, HashMap<&str, u32>) = Default::default();
        for (i, n) in said.iter().enumerate() {
            for t in tree.with_role(*n, Role::Target).filter(|t| tree.node(*t).kind == Kind::Name) {
                *times.entry(tree.name(t)).or_insert(0) += 1;
                if let Some(v) = value(tree, *n) {
                    made.insert(tree.name(t), (v, i));
                }
            }
        }
        made.retain(|n, _| times.get(n) == Some(&1));
        Self { tree, local, given, said, made }
    }

    /// The target of a statement, when it is more than a name of its own.
    fn target(&self, n: NodeId) -> Option<NodeId> {
        self.tree.child(n, Role::Target).filter(|t| !(self.tree.node(*t).kind == Kind::Name && self.local.contains(self.tree.name(*t))))
    }

    fn acts(&self, n: NodeId) -> bool {
        let node = self.tree.node(n);
        let inside = |n: NodeId| { let mut all = vec![n]; let mut found = false; while let Some(x) = all.pop() { found |= matches!(self.tree.node(x).kind, Kind::Call | Kind::Throw | Kind::Yield | Kind::Delete | Kind::Spawn | Kind::Defer); all.extend(parts(self.tree, x)); } found };
        inside(n) || matches!(node.kind, Kind::Assign | Kind::Delete) && self.target(n).is_some()
            // What a function gives back is what it is called for, but for the nothing of a guard.
            || node.kind == Kind::Return && !self.given.is_empty() && value(self.tree, n).is_none_or(|v| self.tree.node(v).kind != Kind::Literal)
    }

    /// It only goes away, or gives nothing: what a condition put before it means is the contrary of what one put around it does.
    fn leaves(&self, n: NodeId) -> bool {
        self.tree.child(n, Role::Then).is_some_and(|t| {
            let all: Vec<NodeId> = if self.tree.node(t).kind == Kind::Block { self.tree.children(t).collect() } else { vec![t] };
            all.len() == 1 && matches!(self.tree.node(all[0]).kind, Kind::Return | Kind::Break | Kind::Continue)
        })
    }
}

/// What comes out of two nodes laid one on the other.
#[derive(Default)]
struct Pair<'a> {
    /// Nodes of each that are in the other.
    here: u32,
    there: u32,
    otherwise: u32,
    values: u32,
    names: Vec<(&'a str, Vec<u64>)>,
    object: bool,
    /// Statements told through the name that they made.
    used_here: Vec<usize>,
    used_there: Vec<usize>,
}

fn words(tree: &Tree, n: NodeId) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    tree.subtree(n).map(|m| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (tree.node(m).kind.word(), tree.node(m).op.word(), tree.name(m)).hash(&mut h);
        h.finish()
    }).collect()
}

/// A constant without its quotes.
fn written(name: &str) -> &str {
    name.trim_matches(['"', '\'', '`'])
}

fn lay<'a>(a: &Code<'a>, x: NodeId, b: &Code<'a>, y: NodeId, deep: usize, out: &mut Pair<'a>) {
    let (x, y) = (bare(a.tree, x), bare(b.tree, y));
    let (p, q) = (a.tree.node(x), b.tree.node(y));
    let (mine, theirs) = (a.tree.name(x), b.tree.name(y));
    let (known, own) = (p.kind == Kind::Name && a.local.contains(mine), q.kind == Kind::Name && b.local.contains(theirs));
    if q.kind == Kind::Name && b.given.contains(theirs) {
        out.here += size(a.tree, x);
        out.there += 1;
        out.names.push((theirs, words(a.tree, x)));
        return;
    }
    if own && known {
        out.here += 1;
        out.there += 1;
        out.names.push((theirs, words(a.tree, x)));
        return;
    }
    if own && deep < DEEP {
        if let Some((v, i)) = b.made.get(theirs) {
            out.used_there.push(*i);
            return lay(a, x, b, *v, deep + 1, out);
        }
    }
    if known && deep < DEEP {
        if let Some((v, i)) = a.made.get(mine) {
            out.used_here.push(*i);
            return lay(a, *v, b, y, deep + 1, out);
        }
    }
    if q.kind == Kind::This && p.kind != Kind::This && matches!(p.kind, Kind::Name | Kind::Member | Kind::Index | Kind::Call) {
        out.here += size(a.tree, x);
        out.there += 1;
        out.object = true;
        out.names.push(("this", words(a.tree, x)));
        return;
    }
    if p.kind != q.kind {
        out.otherwise += 1;
        return;
    }
    out.here += 1;
    out.there += 1;
    let counts = |o: Op| matches!(o, Op::Add | Op::Sub | Op::Mul | Op::Div | Op::IntDiv | Op::Mod);
    let another = match p.kind {
        Kind::Literal => written(mine) != written(theirs),
        Kind::Member => mine != theirs && sci_find::way::inverse(mine, theirs),
        _ => p.op != q.op && counts(p.op) && counts(q.op),
    };
    out.values += u32::from(another);
    out.otherwise += u32::from(p.op != q.op) + u32::from(p.kind != Kind::Function && mine != theirs);
    let (mine, theirs): (Vec<NodeId>, Vec<NodeId>) = (parts(a.tree, x).collect(), parts(b.tree, y).collect());
    let mut free = vec![true; mine.len()];
    for t in &theirs {
        let role = b.tree.node(*t).role;
        match (0..mine.len()).find(|i| free[*i] && a.tree.node(mine[*i]).role == role) {
            Some(i) => {
                free[i] = false;
                lay(a, mine[i], b, *t, deep, out);
            }
            None => out.otherwise += 1,
        }
    }
    out.otherwise += free.iter().filter(|f| **f).count() as u32;
}

/// Both say of what type a name is, and not the same.
fn typed_apart(a: (&Tree, NodeId), b: (&Tree, NodeId)) -> bool {
    let of = |(t, n): (&Tree, NodeId)| {
        let of = t.child(n, Role::Type).map(|x| t.name(x).to_lowercase()).unwrap_or_default();
        of.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !matches!(*w, "" | "const" | "std" | "final" | "static" | "mut")).collect::<Vec<_>>().join(" ")
    };
    let (x, y) = (of(a), of(b));
    let any = |t: &str| matches!(t, "" | "auto" | "var" | "let" | "val" | "any" | "object");
    matches!(a.0.lang.word(), "c" | "cpp" | "csharp" | "java" | "go" | "kotlin" | "swift" | "rust") && !any(&x) && !any(&y) && x != y
}

/// `!a` is `a`, `!=` is `==`: whether the condition was turned.
fn turned(tree: &Tree, n: NodeId) -> (NodeId, bool) {
    let n = bare(tree, n);
    if tree.node(n).kind == Kind::Unary && tree.node(n).op == Op::Not {
        if let Some(v) = parts(tree, n).next() {
            let (inside, other) = turned(tree, v);
            return (inside, !other);
        }
    }
    (n, false)
}

fn statement<'a>(a: &Code<'a>, x: NodeId, b: &Code<'a>, y: NodeId) -> Pair<'a> {
    let mut out = Pair { here: 1, there: 1, ..Pair::default() };
    let (p, q) = (a.tree.node(x), b.tree.node(y));
    let other = u32::from(p.kind == Kind::Let && q.kind == Kind::Let && typed_apart((a.tree, x), (b.tree, y)));
    out.otherwise = other;
    if p.kind == Kind::If && q.kind == Kind::If {
        if let (Some(c), Some(d)) = (a.tree.child(x, Role::Cond), b.tree.child(y, Role::Cond)) {
            let ((c, s), (d, t)) = (turned(a.tree, c), turned(b.tree, d));
            lay(a, c, b, d, 0, &mut out);
            let contrary = |o: Op, u: Op| matches!((o, u), (Op::Eq, Op::Ne) | (Op::Ne, Op::Eq) | (Op::Is, Op::IsNot) | (Op::IsNot, Op::Is) | (Op::Lt, Op::Ge) | (Op::Ge, Op::Lt) | (Op::Gt, Op::Le) | (Op::Le, Op::Gt) | (Op::In, Op::NotIn) | (Op::NotIn, Op::In));
            let opposed = a.tree.node(c).kind == b.tree.node(d).kind && contrary(a.tree.node(c).op, b.tree.node(d).op);
            out.otherwise -= u32::from(opposed);
            // Turned, and not because one goes away where the other goes on.
            out.otherwise += u32::from((s != t) != opposed && a.leaves(x) == b.leaves(y));
            out.here += u32::from(s);
            out.there += u32::from(t);
            // A choice between two values, written as an expression.
            for role in [Role::Then, Role::Else] {
                let of = |c: &Code, n: NodeId| c.tree.child(n, role).filter(|v| c.tree.node(*v).kind != Kind::Block);
                if let (Some(v), Some(w)) = (of(a, x), of(b, y)) {
                    lay(a, v, b, w, 0, &mut out);
                }
            }
        }
        return out;
    }
    let plain = |c: &Code, n: NodeId| { let k = c.tree.node(n).kind; (!matches!(k, Kind::If | Kind::Loop | Kind::Switch | Kind::Case | Kind::Try | Kind::Catch | Kind::With | Kind::Return | Kind::Let | Kind::Assign | Kind::Throw)).then_some(n) };
    if let (Some(v), Some(w)) = (value(a.tree, x).or_else(|| plain(a, x)), value(b.tree, y).or_else(|| plain(b, y))) {
        lay(a, v, b, w, 0, &mut out);
        // The names on the left: one of its own is what the function gives back.
        match (a.target(x), b.target(y)) {
            (Some(s), Some(t)) => lay(a, s, b, t, 0, &mut out),
            (None, None) => {
                if let (Some(s), Some(t)) = (a.tree.child(x, Role::Target), b.tree.child(y, Role::Target)) {
                    out.names.push((b.tree.name(t), words(a.tree, s)));
                    out.here += 1;
                    out.there += 1;
                }
            }
            // What the lines put in a place of their own, the function gives back.
            (Some(s), None) if q.kind == Kind::Return => out.here += size(a.tree, s),
            _ => out.otherwise += 1,
        }
        return out;
    }
    out = Pair { otherwise: other, ..Pair::default() };
    lay(a, x, b, y, 0, &mut out);
    out
}

/// The lines `a` laid on the function `b`. `after`: the names of the lines that are read after them.
pub fn laid<'a>(a: &Code<'a>, b: &Code<'a>, params: usize, after: &HashSet<&str>) -> Laid {
    let sizes = |c: &Code| c.said.iter().map(|n| size(c.tree, *n)).collect::<Vec<_>>();
    let (here, there) = (sizes(a), sizes(b));
    let (n, m) = (here.len(), there.len());
    // The order that lays most of one on the other.
    let mut pairs: Vec<Vec<Option<Pair>>> = a.said.iter().zip(&here).map(|(x, s)| b.said.iter().zip(&there).map(|(y, t)| {
        let p = statement(a, *x, b, *y);
        ((p.here + p.there) as f32 >= SAME * (s + t) as f32 && p.here > 0).then_some(p)
    }).collect()).collect();
    let worth = |p: &Option<Pair>| p.as_ref().map_or(0.0, |p| (p.here + p.there) as f32 - 1.5 * p.otherwise as f32).max(0.0);
    let mut best = vec![vec![0f32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = best[i + 1][j].max(best[i][j + 1]).max(best[i + 1][j + 1] + worth(&pairs[i][j]));
        }
    }
    let (mut left, mut lost) = (vec![true; n], vec![true; m]);
    let mut out = Laid::default();
    let (mut i, mut j, mut names, mut same) = (0, 0, HashMap::<&str, HashSet<Vec<u64>>>::new(), (0u32, 0u32));
    while i < n && j < m {
        let w = worth(&pairs[i][j]);
        if w > 0.0 && best[i][j] == best[i + 1][j + 1] + w {
            let p = pairs[i][j].take().unwrap_or_default();
            (left[i], lost[j]) = (false, false);
            p.used_here.iter().for_each(|k| left[*k] = false);
            p.used_there.iter().for_each(|k| lost[*k] = false);
            out.otherwise += p.otherwise;
            out.values += p.values;
            out.object |= p.object;
            same.0 += p.here.min(here[i]);
            same.1 += p.there.min(there[j]);
            p.names.into_iter().for_each(|(k, v)| { names.entry(k).or_default().insert(v); });
            (i, j) = (i + 1, j + 1);
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let of = |used: &[bool], sizes: &[u32], same: u32| {
        let all: u32 = sizes.iter().sum();
        // Told through a name: held as a whole.
        let left: u32 = used.iter().zip(sizes).filter(|x| *x.0).map(|x| x.1).sum();
        if left == 0 { 1.0 - (same as f32 / all.max(1) as f32).min(1.0) } else { (left as f32 / all.max(1) as f32).max(1.0 - same as f32 / all.max(1) as f32) }
    };
    (out.left_here, out.left_there) = (of(&left, &here, same.0), of(&lost, &there, same.1));
    let apart = |c: &Code, left: &[bool]| c.said.iter().zip(left).filter(|(n, l)| **l && c.acts(**n)).count() as u32;
    (out.acts_here, out.acts_there) = (apart(a, &left), apart(b, &lost));
    // A name made by a statement that stays where it is does not come out of the call.
    let made = |n: NodeId| a.tree.with_role(n, Role::Target).map(|t| a.tree.name(t)).filter(|n| after.contains(n));
    out.gives = a.said.iter().zip(&left).filter(|x| !*x.1).flat_map(|x| made(*x.0)).collect::<HashSet<_>>().len() as u32;
    out.statements_here = left.iter().filter(|l| **l).count() as u32;
    out.torn = names.values().map(|v| v.len() as u32 - 1).sum();
    out.bound = if params == 0 { -1.0 } else { names.keys().filter(|k| b.given.contains(**k)).count() as f32 / params as f32 };
    out
}

/// Whether something in `n` goes out of it: what a function written inside gives back does not, nor what leaves a loop that is inside.
pub fn goes(tree: &Tree, n: NodeId, looped: bool) -> bool {
    match tree.node(n).kind {
        Kind::Function => false,
        Kind::Return => true,
        Kind::Break | Kind::Continue => !looped,
        k => { let looped = looped || matches!(k, Kind::Loop | Kind::Switch); tree.children(n).any(|c| goes(tree, c, looped)) }
    }
}

/// Whether a function gives a value back.
pub fn valued(tree: &Tree, n: NodeId) -> bool {
    tree.node(n).kind == Kind::Return && tree.node(n).size > 1 || tree.node(n).kind != Kind::Function && tree.children(n).any(|c| valued(tree, c))
}

/// Names made by these statements of `function` and read after them, and whether what follows only gives one of them back.
pub fn after<'a>(tree: &'a Tree, function: NodeId, nodes: &[NodeId]) -> (HashSet<&'a str>, bool) {
    let (Some(first), Some(last)) = (nodes.first(), nodes.last()) else { return Default::default() };
    let end = last + tree.node(*last).size;
    let whole = function + tree.node(function).size;
    let block = tree.subtree(function).filter(|b| tree.node(*b).kind == Kind::Block && *b < *first && *first < *b + tree.node(*b).size).last();
    let scope = block.map_or(whole, |b| b + tree.node(b).size);
    // Where a block holds its names, those declared in it are not read out of it.
    let held = !matches!(tree.lang.word(), "python" | "ruby" | "php");
    let declared: HashSet<&str> = nodes.iter().filter(|n| held && tree.node(**n).kind == Kind::Let).flat_map(|n| tree.with_role(*n, Role::Target)).map(|t| tree.name(t)).collect();
    let made = nodes.iter().flat_map(|n| tree.subtree(*n)).filter(|n| tree.node(*n).kind == Kind::Name && tree.node(*n).role == Role::Target).map(|n| tree.name(n));
    let read: HashSet<&str> = (end..scope).filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n)).collect();
    let beyond: HashSet<&str> = (scope..whole).filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n)).collect();
    let out: HashSet<&str> = made.filter(|n| read.contains(n) || !declared.contains(n) && beyond.contains(n)).collect();
    let rest: Vec<NodeId> = block.map(|b| tree.children(b).filter(|n| *n >= end).collect()).unwrap_or_default();
    let given = |n: NodeId| { let v = value(tree, n).unwrap_or(n); tree.node(v).kind == Kind::Name && out.contains(tree.name(v)) };
    let ends = scope == whole && rest.len() == 1 && given(rest[0]);
    (out, ends)
}

/// Whether one file is made from the other, or is a copy of it: most of what the shorter one names is in the other.
pub fn mirrored(a: &[&str], b: &[&str]) -> bool {
    let (x, y): (HashSet<&&str>, HashSet<&&str>) = (a.iter().filter(|n| !n.is_empty()).collect(), b.iter().filter(|n| !n.is_empty()).collect());
    let least = x.len().min(y.len());
    least >= 3 && 2 * x.intersection(&y).count() >= least
}

/// Whether the function cannot be called from there: private to another file, inside another function, or a method of an object nobody gives.
/// `there`: its text and its place in it, `here`: the function that holds the lines, with whether both are in one file, one folder, one class.
pub fn apart(path: &str, there: (&Tree, NodeId), here: NodeId, (file, folder, class): (bool, bool, bool), object: bool) -> bool {
    let (tree, f) = there;
    let node = tree.node(f);
    let name = tree.name(f).rsplit(['.', ':']).next().unwrap_or("");
    let method = node.flags & flag::METHOD != 0;
    let hidden = node.flags & flag::PRIVATE != 0 || name.starts_with(['_', '#']) || tree.lang.word() == "go" && !folder && !name.starts_with(char::is_uppercase) || matches!(tree.lang.word(), "c" | "cpp") && node.flags & flag::STATIC != 0 && !method;
    let holds = |g: NodeId, n: NodeId| g < n && n < g + tree.node(g).size;
    let inside = tree.functions().filter(|g| holds(*g, f)).any(|g| !(file && (holds(g, here) || g == here)));
    // A script whose name is no name cannot be imported.
    let stem = path.rsplit('/').next().unwrap_or("").strip_suffix(".py").unwrap_or("-");
    let script = !file && tree.lang.word() == "python" && !stem.chars().all(|c| c.is_alphanumeric() || c == '_');
    script || hidden && !file || inside || method && node.flags & (flag::STATIC | flag::CONSTRUCTOR) == 0 && !class && !object
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pair::Text;

    /// The body of the first function of `lines`, less `skip` statements, laid on the function `helper`.
    fn of(path: &str, lines: &str, skip: usize, helper: &str) -> Laid {
        let text = |s: &str| Text::of(path, s.as_bytes()).unwrap();
        let (a, b) = (text(lines), text(helper));
        let first = |t: &Text| t.tree.functions().next().unwrap();
        let (f, g) = (first(&a), first(&b));
        let (mine, theirs) = (crate::lines::locals(&a.tree, f), crate::lines::locals(&b.tree, g));
        let nodes = crate::lines::body(&a.tree, f)[skip..].to_vec();
        laid(&Code::new(&a.tree, &nodes, &mine, None), &Code::new(&b.tree, &crate::lines::body(&b.tree, g), &theirs, Some(g)), 1, &after(&a.tree, f, &nodes).0)
    }

    #[test]
    fn a_guard_and_other_names_are_a_call() {
        let l = of("a.cpp", "void f(Star* s, const float mid[3]) {\n  s->on = 1;\n  const int place = s->at != 0 ? word(s->at + kPlace) : 0;\n  if (place != 0) {\n    word(place + 4) = bits(mid[0]);\n    word(place + 8) = bits(mid[1]);\n  }\n}\n", 1,
            "void g(int at, const float pos[3]) {\n  const int p = at != 0 ? word(at + kPlace) : 0;\n  if (p == 0) return;\n  word(p + 4) = bits(pos[0]);\n  word(p + 8) = bits(pos[1]);\n}\n");
        assert_eq!((l.acts_there, l.acts_here, l.statements_here, l.otherwise, l.torn), (0, 0, 0, 0, 0), "{l:?}");
        assert!(l.left_there < 0.2 && l.left_here < 0.2, "{l:?}");
    }

    #[test]
    fn a_name_that_is_no_parameter_is_not_a_call() {
        let l = of("a.ts", "function f(message: string, failed: boolean) {\n  entry.textContent = message;\n  entry.classList.toggle('error', failed);\n}\n", 0,
            "function g(message: string, failed: boolean) {\n  status.textContent = message;\n  status.classList.toggle('error', failed);\n}\n");
        assert_eq!((l.otherwise, l.acts_there, l.torn), (2, 0, 0), "{l:?}");
    }

    #[test]
    fn what_the_function_does_more_is_left() {
        let l = of("a.py", "def f(g):\n    g.source.clear()\n    g.root = 0\n", 0, "def g(g):\n    g.source.clear()\n    g.scene.clear()\n    g.drawn.clear()\n");
        assert!(l.acts_there >= 1 && l.left_there > 0.3, "{l:?}");
    }

    #[test]
    fn a_value_given_back_is_the_name_it_is_put_in() {
        let l = of("a.py", "def f(rows):\n    total = sum(r.size for r in rows)\n    mean = total / len(rows)\n    show(mean)\n", 0, "def g(items):\n    return sum(r.size for r in items) / len(items)\n");
        assert_eq!((l.acts_there, l.otherwise, l.torn), (0, 0, 0), "{l:?}");
        assert_eq!(l.statements_here, 1, "{l:?}");
    }

    #[test]
    fn a_type_is_a_part_of_what_is_done() {
        let l = of("a.cpp", "float f(int b) {\n  float x;\n  memcpy(&x, &b, sizeof(x));\n  return x;\n}\n", 0, "uint32_t g(float f) {\n  uint32_t b;\n  memcpy(&b, &f, sizeof(b));\n  return b;\n}\n");
        assert_eq!((l.acts_there, l.otherwise), (0, 1), "{l:?}");
    }

    #[test]
    fn another_value_given_back_is_left_there() {
        let l = of("a.py", "def f(con, args):\n    pred = chosen(con, args)\n    rows = read(con, pred, False)\n    return rows\n", 0, "def g(con, args):\n    pred = chosen(con, args)\n    return ' WHERE ' + pred\n");
        assert_eq!(l.acts_there, 1, "{l:?}");
    }

    #[test]
    fn a_name_of_a_block_is_not_read_after_it() {
        let text = Text::of("a.ts", b"function f(d: any) {\n  if (d) {\n    const url = make(d);\n    open(url);\n  }\n  const url = d.url;\n  return url;\n}\n").unwrap();
        let f = text.tree.functions().next().unwrap();
        let block = text.tree.subtree(f).filter(|n| text.tree.node(*n).kind == Kind::Block).nth(1).unwrap();
        assert!(after(&text.tree, f, &text.tree.children(block).collect::<Vec<_>>()).0.is_empty());
    }

    #[test]
    fn what_a_function_inside_gives_back_does_not_go_out() {
        let text = Text::of("a.ts", b"function f(u: any) {\n  later(() => drop(u));\n  for (const x of u) { if (x) continue; }\n  if (u) return 1;\n}\n").unwrap();
        let f = text.tree.functions().next().unwrap();
        assert_eq!(crate::lines::body(&text.tree, f).into_iter().map(|n| goes(&text.tree, n, false)).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn one_parameter_is_one_value() {
        let l = of("a.py", "def f(a, b):\n    send(a.left)\n    close(b.right)\n", 0, "def g(x):\n    send(x)\n    close(x)\n");
        assert_eq!((l.torn, l.otherwise), (1, 0), "{l:?}");
    }
}
