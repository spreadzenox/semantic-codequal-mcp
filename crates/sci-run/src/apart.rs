//! What two functions do not both say, node by node, and whether it was run.
//! Agreeing in every world proves nothing of a part that no world reached.
use crate::align::Aligned;
use crate::interp::{enclosing_class, method_in, Hole, M};
use crate::text;
use crate::{params, Given, Side};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use std::collections::{HashMap, HashSet};

/// What differs once the locals have the same names.
#[derive(Default)]
pub struct Apart {
    /// Of each function: a node, and whether all it holds differs too.
    parts: [Vec<(NodeId, bool)>; 2],
    /// A type, a decorator or a parameter differs: nothing that runs.
    written: bool,
    /// Numbers are of another size or sign, or cast on one side only.
    pub numbers: bool,
    /// Something the worlds do not show: what is waited for, what a move
    /// leaves behind, how wide a slot is, an address, the name of a property.
    unseen: bool,
}

/// The types of numbers a type is made of.
fn numbers(ty: &str) -> HashSet<&str> {
    const WORDS: &str = " int long short char byte sbyte unsigned signed uint ulong ushort float double decimal i8 i16 i32 i64 i128 u8 u16 u32 u64 \
        u128 usize isize f32 f64 int8 int16 int32 int64 uint8 uint16 uint32 uint64 float32 float64 size_t ssize_t int8_t int16_t int32_t int64_t \
        uint8_t uint16_t uint32_t uint64_t uintptr uintptr_t intptr_t nint nuint rune wchar_t char8_t char16_t char32_t ";
    ty.split(|c: char| c != '_' && !c.is_alphanumeric()).filter(|w| !w.is_empty() && WORDS.contains(&format!(" {w} "))).collect()
}

/// Pairs of statements compared in one block, at most.
const PAIRS: usize = 40_000;

struct Walk<'t> {
    trees: [&'t Tree; 2],
    /// Digest of each node with the locals left blank, from the function on.
    words: [Vec<u64>; 2],
    from: [NodeId; 2],
    locals: [HashSet<&'t str>; 2],
    names: [HashMap<&'t str, &'t str>; 2],
    out: Apart,
}

/// Names bound inside the function. Those of its file are not its own.
fn locals((tree, f): Side<'_>) -> HashSet<&str> {
    let mut out = HashSet::new();
    for id in tree.subtree(f).skip(1) {
        let node = tree.node(id);
        let binds = matches!(node.kind, Kind::Param | Kind::Function) || node.role == Role::Target;
        if binds {
            let inside = tree.subtree(id).filter(|n| *n == id || matches!(node.kind, Kind::List | Kind::Tuple | Kind::Spread));
            out.extend(inside.filter(|n| matches!(tree.node(*n).kind, Kind::Name | Kind::Param | Kind::Function)).map(|n| tree.name(n)));
        }
    }
    for id in tree.subtree(f).filter(|n| tree.node(*n).kind == Kind::ScopeDecl) {
        tree.subtree(id).for_each(|n| {
            out.remove(tree.name(n));
        });
    }
    tree.held(f).into_iter().chain([""]).for_each(|name| {
        out.remove(name);
    });
    out
}

fn documents(tree: &Tree, id: NodeId, within: Kind) -> bool {
    let node = tree.node(id);
    // In Swift it is given to the braces around it.
    within == Kind::Block && node.kind == Kind::Literal && node.op == Op::Str && tree.lang != Lang::Swift
}

/// The name or the value a node says, when it is not a local.
fn said(tree: &Tree, id: NodeId) -> String {
    let node = tree.node(id);
    match (node.kind, node.op) {
        (Kind::Literal, Op::Str | Op::Char | Op::Bytes) => format!("{:?}", text::string(tree.name(id), tree.lang)),
        // Its parts are nodes: only the text around them is said here.
        (Kind::Template, _) => {
            let (mut out, mut at) = (String::new(), node.start);
            let text = tree.name(id);
            for part in tree.with_role(id, Role::Part).map(|p| *tree.node(p)) {
                out.push_str(text.get((at - node.start) as usize..(part.start.max(at) - node.start) as usize).unwrap_or("?"));
                out.push('{');
                at = part.end.max(at);
            }
            out.push_str(text.get((at - node.start) as usize..).unwrap_or(""));
            out
        }
        _ => tree.name(id).to_owned(),
    }
}

impl<'t> Walk<'t> {
    fn local(&self, p: usize, id: NodeId) -> bool {
        matches!(self.trees[p].node(id).kind, Kind::Name | Kind::Param | Kind::Function) && self.locals[p].contains(self.trees[p].name(id))
    }

    fn digest(&self, p: usize, f: NodeId) -> Vec<u64> {
        let tree = self.trees[p];
        let mut out = vec![0; tree.node(f).size as usize];
        // Children come after their parent.
        for id in tree.subtree(f).rev() {
            let node = tree.node(id);
            let word = if self.local(p, id) { 1 } else { crate::world::hash_str(&said(tree, id)) };
            let own = crate::world::mix(u64::from(node.kind as u8) << 8 | u64::from(node.op as u8), u64::from(node.flags));
            let of = |h, c: NodeId| crate::world::mix(crate::world::mix(h, tree.node(c).role as u64), out[(c - f) as usize]);
            out[(id - f) as usize] = tree.children(id).filter(|c| !documents(tree, *c, node.kind)).fold(crate::world::mix(own, word), of);
        }
        out
    }

    /// What a node says, and what it is to the one that holds it.
    fn word(&self, p: usize, id: NodeId) -> u64 {
        crate::world::mix(self.words[p][(id - self.from[p]) as usize], self.trees[p].node(id).role as u64)
    }

    /// The types written on two nodes are not the same.
    fn types(&mut self, x: NodeId, y: NodeId) {
        let of = |t: &'t Tree, id: NodeId| -> HashSet<&'t str> { t.with_role(id, Role::Type).flat_map(|c| numbers(t.name(c))).collect() };
        let (left, right) = (of(self.trees[0], x), of(self.trees[1], y));
        self.out.written = true;
        let numbers = !left.is_empty() && !right.is_empty() && left != right;
        self.out.numbers |= numbers;
        let any = |t: &Tree, id: NodeId, mark: &[&str]| t.with_role(id, Role::Type).any(|c| mark.iter().any(|m| t.name(c).contains(m)));
        let either = |mark: &[&str]| [any(self.trees[0], x, mark), any(self.trees[1], y, mark)];
        // What is written through a pointer takes the room of its type.
        self.out.unseen |= numbers && matches!(self.trees[0].lang, Lang::C | Lang::Cpp) && either(&["*", "["]).contains(&true);
        // `T&&` may be emptied.
        let moved = either(&["&&"]);
        self.out.unseen |= self.trees[0].lang == Lang::Cpp && moved[0] != moved[1];
        // Its type alone says what is in it, or what will be put there.
        let empty = |t: &Tree, id: NodeId| match t.node(id).kind {
            Kind::Let => t.child(id, Role::Value).is_none(),
            kind => kind == Kind::Composite && t.lang == Lang::Go,
        };
        self.out.unseen |= !numbers && empty(self.trees[0], x) && empty(self.trees[1], y);
    }

    fn mark(&mut self, x: NodeId, y: NodeId, whole: bool) {
        self.out.parts[0].push((x, whole));
        self.out.parts[1].push((y, whole));
    }

    fn bind(&mut self, x: &'t str, y: &'t str) -> bool {
        let [to, from] = &mut self.names;
        *to.entry(x).or_insert(y) == y && *from.entry(y).or_insert(x) == x
    }

    fn walk(&mut self, x: NodeId, y: NodeId) {
        let [a, b] = self.trees;
        let (n, m) = (*a.node(x), *b.node(y));
        if n.kind != m.kind {
            // A cast on one side only may cut a number, which executing does not do.
            let cut = |t: &Tree, id: NodeId| t.node(id).kind == Kind::Cast && t.child(id, Role::Type).is_some_and(|ty| !numbers(t.name(ty)).is_empty());
            self.out.numbers |= cut(a, x) || cut(b, y);
            return self.mark(x, y, true);
        }
        let same = match (self.local(0, x), self.local(1, y)) {
            (true, true) => self.bind(a.name(x), b.name(y)),
            (false, false) => said(a, x) == said(b, y),
            _ => false,
        };
        if !same || n.op != m.op || n.flags != m.flags {
            self.mark(x, y, false);
            self.out.unseen |= (n.flags ^ m.flags) & flag::ASYNC != 0;
            self.out.unseen |= n.kind == Kind::Param && (n.flags | m.flags) & flag::HELD != 0;
        }
        let children = |t: &Tree, id: NodeId| {
            let kind = t.node(id).kind;
            t.children(id).filter(|c| !documents(t, *c, kind)).collect::<Vec<_>>()
        };
        let (mut p, mut q) = (children(a, x), children(b, y));
        // Types and decorators are not run; a cast to a type is.
        let marks = |t: &Tree, l: &[NodeId], p: usize, w: &Self| -> Vec<u64> {
            l.iter().filter(|c| matches!(t.node(**c).role, Role::Type | Role::TypeParam | Role::Decorator)).map(|c| w.word(p, *c)).collect()
        };
        if marks(a, &p, 0, self) != marks(b, &q, 1, self) {
            self.types(x, y);
            if matches!(n.kind, Kind::Cast | Kind::Catch | Kind::Composite | Kind::Call) {
                self.mark(x, y, false);
            }
        }
        let runs = |t: &Tree, c: &NodeId| !matches!(t.node(*c).role, Role::Type | Role::TypeParam | Role::Decorator);
        p.retain(|c| runs(a, c));
        q.retain(|c| runs(b, c));
        let alike = p.len() == q.len() && p.iter().zip(&q).all(|(x, y)| a.node(*x).role == b.node(*y).role);
        if alike && n.kind != Kind::Block {
            p.into_iter().zip(q).for_each(|(x, y)| self.deeper(x, y));
        } else {
            self.lists(&p, &q);
        }
    }

    fn deeper(&mut self, x: NodeId, y: NodeId) {
        stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || self.walk(x, y));
    }

    /// Two lists: what is in both, in order, then what looks like it.
    fn lists(&mut self, p: &[NodeId], q: &[NodeId]) {
        let (n, m) = (p.len(), q.len());
        if n * m > PAIRS {
            self.out.parts[0].extend(p.iter().map(|x| (*x, true)));
            self.out.parts[1].extend(q.iter().map(|y| (*y, true)));
            return;
        }
        let (left, right): (Vec<_>, Vec<_>) = (p.iter().map(|x| self.word(0, *x)).collect(), q.iter().map(|y| self.word(1, *y)).collect());
        let mut most = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                most[i][j] = if left[i] == right[j] { most[i + 1][j + 1] + 1 } else { most[i + 1][j].max(most[i][j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut alone: [Vec<NodeId>; 2] = Default::default();
        while i < n || j < m {
            if i < n && j < m && left[i] == right[j] {
                self.gap(&mut alone);
                self.deeper(p[i], q[j]);
                (i, j) = (i + 1, j + 1);
            } else if j == m || i < n && most[i + 1][j] >= most[i][j + 1] {
                alone[0].push(p[i]);
                i += 1;
            } else {
                alone[1].push(q[j]);
                j += 1;
            }
        }
        self.gap(&mut alone);
    }

    /// Between two things both say: pair those of one kind, in order.
    fn gap(&mut self, alone: &mut [Vec<NodeId>; 2]) {
        let [left, right] = std::mem::take(alone);
        let mut next = 0;
        for x in left {
            let (kind, role) = (self.trees[0].node(x).kind, self.trees[0].node(x).role);
            let twin = (next..right.len()).find(|j| self.trees[1].node(right[*j]).kind == kind && self.trees[1].node(right[*j]).role == role);
            match twin {
                Some(j) => {
                    self.out.parts[1].extend(right[next..j].iter().map(|y| (*y, true)));
                    self.deeper(x, right[j]);
                    next = j + 1;
                }
                None => self.out.parts[0].push((x, true)),
            }
        }
        self.out.parts[1].extend(right[next..].iter().map(|y| (*y, true)));
    }
}

/// Compare what is written, the parameters matched as `given`.
pub fn apart(a: Side<'_>, b: Side<'_>, given: &[Given]) -> Apart {
    let mut walk = Walk {
        trees: [a.0, b.0],
        words: Default::default(),
        from: [a.1, b.1],
        locals: [locals(a), locals(b)],
        names: Default::default(),
        out: Apart::default(),
    };
    // A function that calls itself says its own name: that name is local
    // here, also in the digests that pair the statements.
    if !walk.locals[0].contains(a.0.name(a.1)) && !walk.locals[1].contains(b.0.name(b.1)) && !a.0.name(a.1).is_empty() && !b.0.name(b.1).is_empty() {
        walk.locals[0].insert(a.0.name(a.1));
        walk.locals[1].insert(b.0.name(b.1));
        walk.bind(a.0.name(a.1), b.0.name(b.1));
    }
    walk.words = [walk.digest(0, a.1), walk.digest(1, b.1)];
    let (pa, pb) = (params(a.0, a.1), params(b.0, b.1));
    walk.out.written |= pa.len() != pb.len();
    for (j, g) in given.iter().enumerate() {
        match g {
            Given::By(i) if *i < pa.len() && j < pb.len() => {
                walk.out.written |= *i != j;
                walk.out.unseen |= *i != j && b.0.node(pb[j]).is(flag::HELD);
                walk.deeper(pa[*i], pb[j]);
            }
            _ => walk.out.written = true,
        }
    }
    let other = |t: &Tree, f: NodeId, w: &Walk<'_>, p: usize| -> Vec<u64> {
        let kept = t.children(f).filter(|c| matches!(t.node(*c).role, Role::Type | Role::TypeParam | Role::Decorator));
        kept.map(|c| w.word(p, c)).collect()
    };
    if other(a.0, a.1, &walk, 0) != other(b.0, b.1, &walk, 1) {
        walk.types(a.1, b.1);
    }
    let (x, y) = (a.0.node(a.1).flags, b.0.node(b.1).flags);
    walk.out.written |= x != y || a.0.lang.family() != b.0.lang.family();
    walk.out.unseen |= (x ^ y) & flag::ASYNC != 0;
    if let (Some(x), Some(y)) = (a.0.child(a.1, Role::Body), b.0.child(b.1, Role::Body)) {
        walk.deeper(x, y);
    }
    let moves = |(t, f): Side<'_>| t.subtree(f).filter(|n| t.node(*n).role == Role::Callee && matches!(t.name(*n), "move" | "std::move")).count();
    walk.out.unseen |= a.0.lang == Lang::Cpp && moves(a) != moves(b);
    let addresses = |p: usize, t: &Tree| {
        let nodes = walk.out.parts[p].iter().flat_map(|(id, whole)| if *whole { t.subtree(*id) } else { *id..id + 1 });
        nodes.filter(|n| t.node(*n).kind == Kind::Unary && t.node(*n).op == Op::Ref).count()
    };
    walk.out.unseen |= matches!(a.0.lang, Lang::C | Lang::Cpp | Lang::Go) && addresses(0, a.0) != addresses(1, b.0);
    walk.out
}

/// The function of the file, or of the class, that `f` calls by this name.
pub fn helper((tree, f): Side<'_>, callee: NodeId) -> Option<NodeId> {
    let name = tree.name(callee);
    let own = || enclosing_class(tree, f).and_then(|c| method_in(tree, c, name));
    match tree.node(callee).kind {
        Kind::Name => {
            // `function same() {}` or `const same = () => {}`
            let made = |c: NodeId| match tree.node(c).kind {
                Kind::Function => Some(c).filter(|c| tree.name(*c) == name),
                Kind::Let if tree.child(c, Role::Target).is_some_and(|t| tree.name(t) == name) => tree.child(c, Role::Value).filter(|v| tree.node(*v).kind == Kind::Function),
                _ => None,
            };
            tree.tops().into_iter().find_map(made).or_else(own)
        }
        Kind::Member if tree.child(callee, Role::Object).is_some_and(|o| tree.node(o).kind == Kind::This) => own(),
        _ => None,
    }
}

/// Is `child` only run when something says so?
fn chosen(parent: Kind, op: Op, child: Role) -> bool {
    match parent {
        Kind::Block | Kind::Module => true,
        Kind::If => matches!(child, Role::Then | Role::Else),
        Kind::Binary => child == Role::Right && matches!(op, Op::And | Op::Or | Op::Nullish),
        Kind::Comp => matches!(child, Role::Value | Role::Key),
        Kind::Clause => child == Role::Guard,
        Kind::Param => child == Role::Default,
        Kind::Try => matches!(child, Role::Else | Role::Finally),
        _ => child == Role::Body,
    }
}

impl Apart {
    /// Nothing differs but the names of the locals.
    pub fn none(&self) -> bool {
        !self.written && self.idle()
    }

    /// Nothing that runs differs.
    pub fn idle(&self) -> bool {
        self.parts.iter().all(Vec::is_empty)
    }

    /// What differs in one of the two.
    pub fn parts(&self, p: usize) -> &[(NodeId, bool)] {
        &self.parts[p]
    }

    /// Leave out what is said to be a parameter of the merged function.
    pub fn untold(mut self, both: [Side<'_>; 2], al: &Aligned) -> Apart {
        let told = al.holes.iter().map(|(x, hole)| match hole {
            Hole::Value(y) | Hole::Attribute(y) | Hole::Template(y) => [*x, *y],
        });
        let told: Vec<_> = told.collect();
        for p in 0..2 {
            let (tree, f) = both[p];
            let blocks = tree.subtree(f).filter(|n| al.optional && tree.node(*n).kind == Kind::Block);
            let statements: HashSet<NodeId> = blocks.flat_map(|b| tree.children(b)).collect();
            self.parts[p].retain(|(id, whole)| !(*whole && statements.contains(id)) && !told.iter().any(|t| tree.subtree(t[p]).contains(id)));
        }
        self
    }

    /// Was all that differs reached in the worlds compared? `sides`: those looked at.
    pub fn reached(&self, m: &M<'_>, both: [Side<'_>; 2], sides: std::ops::Range<usize>) -> bool {
        !self.unseen && sides.into_iter().all(|p| {
            let (tree, f) = both[p];
            let mut parent: HashMap<NodeId, NodeId> = HashMap::new();
            // Functions of the file that only one of the two calls are a part of what differs.
            let calls = self.parts[p].iter().flat_map(|(id, whole)| if *whole { tree.subtree(*id) } else { *id..id + 1 });
            let bodies: Vec<NodeId> = calls.filter(|n| tree.node(*n).role == Role::Callee).filter_map(|c| helper(both[p], c)).filter(|g| *g != f).collect();
            for id in bodies.iter().chain([&f]).flat_map(|g| tree.subtree(*g)) {
                parent.extend(tree.children(id).map(|c| (c, id)));
            }
            let run = |id: NodeId| {
                let Some(up) = parent.get(&id) else { return true };
                let (above, own) = (tree.node(*up), tree.node(id));
                // What a scope defers runs in its place.
                let id = if own.kind == Kind::Defer { tree.child(id, Role::Value).unwrap_or(id) } else { id };
                !chosen(above.kind, above.op, own.role) || documents(tree, id, above.kind) || m.met.has(p as u8, id)
            };
            // Taken and not taken.
            let both_ways = |id: NodeId| [true, false].iter().all(|s| m.sides.contains(&(p as u8, id, *s)));
            let asks = |id: NodeId| {
                let node = tree.node(id);
                matches!(node.kind, Kind::If | Kind::Loop | Kind::Clause) || node.kind == Kind::Binary && (matches!(node.op, Op::And | Op::Or | Op::Nullish) || node.op.compares())
            };
            let all_run = |mut nodes: std::ops::Range<NodeId>| nodes.all(|n| run(n) && (!asks(n) || both_ways(n)));
            bodies.iter().all(|g| all_run(tree.subtree(*g))) && self.parts[p].iter().all(|(id, whole)| {
                let mut at = *id;
                let mut decides = true;
                while let Some(up) = parent.get(&at) {
                    let role = tree.node(at).role;
                    // A part of a condition: both answers were seen.
                    decides &= !matches!(role, Role::Then | Role::Else | Role::Body) && !matches!(tree.node(*up).kind, Kind::Block | Kind::Function);
                    let condition = matches!(role, Role::Cond | Role::Guard) || tree.node(*up).kind == Kind::Case && role == Role::Pattern;
                    if !run(at) || decides && condition && !(both_ways(*up) || both_ways(at)) {
                        return false;
                    }
                    at = *up;
                }
                (!asks(*id) || both_ways(*id)) && (!*whole || all_run(tree.subtree(*id)))
            })
        })
    }
}
