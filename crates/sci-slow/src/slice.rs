//! The loop and what it needs, as a function of their own: it can be run
//! without the rest, on inputs of any size.
use crate::edit::Edits;
use crate::facts::{Cx, How, Shape};
use sci_uast::{Kind, Lang, Node, NodeId, Op, Role, Tree, NONE};
use std::collections::BTreeSet;
use std::ops::Range;

pub struct Slice {
    pub tree: Tree,
    pub function: NodeId,
    /// Copied subtrees: where they were, where they are.
    moved: Vec<(Range<NodeId>, NodeId)>,
}

impl Slice {
    pub fn at(&self, id: NodeId) -> Option<NodeId> {
        self.moved.iter().find(|(r, _)| r.contains(&id)).map(|(r, to)| to + (id - r.start))
    }
}

/// What to cut, in positions of the source, and what is given and read around it.
#[derive(Clone, Debug)]
pub struct Cut {
    /// Statements taken alone, before the region.
    alone: Vec<(u32, u32)>,
    region: (u32, u32),
    given: Vec<(String, Option<String>)>,
    read: Vec<String>,
    /// The list that became a set: only its length can be compared.
    pub sized: Option<String>,
    fixed: bool,
}

fn block_of(cx: &Cx, lo: u32, hi: u32) -> Option<NodeId> {
    let t = cx.t;
    let mut at = 0;
    let mut best = 0;
    // Down through the children that hold both ends.
    loop {
        if matches!(cx.kind(at), Kind::Block | Kind::Module) {
            best = at;
        }
        let next = t.children(at).find(|c| t.node(*c).start <= lo && hi <= t.node(*c).end && t.node(*c).size > 1);
        match next {
            Some(n) => at = n,
            None => return Some(best),
        }
    }
}

/// The region that holds the loop and every change but the imports.
pub fn cut(cx: &Cx, turn: NodeId, edits: &Edits) -> Option<Cut> {
    let t = cx.t;
    let home = cx.home(turn);
    let body = t.node(home);
    let inside: Vec<_> = edits.0.iter().filter(|e| e.start >= body.start && e.end <= body.end && (home != 0 || e.start >= first_statement(cx))).collect();
    let n = t.node(turn);
    let lo = inside.iter().map(|e| e.start).chain([n.start]).min()?;
    let hi = inside.iter().map(|e| e.end).chain([n.end]).max()?;
    let block = block_of(cx, lo, n.end.max(inside.iter().filter(|e| e.start < e.end).map(|e| e.end).max().unwrap_or(0)))?;
    if block < home {
        return None;
    }
    let all: Vec<NodeId> = t.children(block).collect();
    let first = all.iter().position(|c| t.node(*c).end > lo)?;
    // A line added after a statement goes with it.
    let first = first - (first > 0 && inside.iter().any(|e| e.start == lo && e.start == e.end && e.text.starts_with('\n'))) as usize;
    let last = all.iter().rposition(|c| t.node(*c).start < hi.max(n.start + 1))?;
    if first > last {
        return None;
    }
    let region: Vec<NodeId> = all[first..=last].to_vec();
    let vars = cx.vars(home);
    let used: BTreeSet<String> = region.iter().flat_map(|s| cx.names_in(*s)).collect();
    // `seen = []` above the loop: the run must start from there too.
    let mut alone = Vec::new();
    let mut bound: BTreeSet<&String> = BTreeSet::new();
    let mut more = BTreeSet::new();
    for s in &all[..first] {
        if !matches!(cx.kind(*s), Kind::Let | Kind::Assign) || t.node(*s).op != Op::None {
            continue;
        }
        let targets: Vec<NodeId> = t.with_role(*s, Role::Target).collect();
        let [target] = targets[..] else { continue };
        // `var queue = start` is another list in Swift.
        let copy = |v| t.lang == Lang::Swift && cx.kind(v) == Kind::Name && cx.text(*s).starts_with("var ");
        let plain = t.child(*s, Role::Value).is_none_or(|v| copy(v) || t.node(v).size <= 3 && !matches!(cx.kind(v), Kind::Name | Kind::Member | Kind::Index));
        if let (true, Some(name)) = (plain && cx.kind(target) == Kind::Name, used.get(t.name(target))) {
            alone.push((t.node(*s).start, t.node(*s).end));
            bound.insert(name);
            if t.child(*s, Role::Value).is_some_and(copy) {
                more.extend(cx.names_in(*s).into_iter().filter(|n| !used.contains(n)));
            }
        }
    }
    let within = |id: NodeId| region.iter().any(|s| t.subtree(*s).contains(&id));
    let mut given = Vec::new();
    let mut read = Vec::new();
    for name in used.iter().chain(&more) {
        let Some(v) = vars.get(name) else { continue };
        let mut defs = v.defs.iter().filter(|d| !within(d.node));
        let outside = defs.clone().next().is_some();
        if outside && !bound.contains(name) {
            let written = defs.find_map(|d| d.ty).map(|ty| t.name(ty).to_owned());
            given.push((name.clone(), written.or_else(|| guess(cx, name, home))));
        }
        let set = v.defs.iter().any(|d| within(d.node) && !matches!(d.how, How::Param | How::Each) || bound.contains(name));
        let later = v.uses.iter().any(|u| !within(*u) && t.node(*u).start >= hi && t.node(*u).role != Role::Target);
        if set && later {
            read.push(name.clone());
        }
    }
    let region = (t.node(region[0]).start, t.node(*region.last()?).end.max(hi));
    Some(Cut { alone, region, given, read, sized: None, fixed: false })
}

/// What a name without a type must be for the code to run.
fn guess(cx: &Cx, name: &str, home: NodeId) -> Option<String> {
    let t = cx.t;
    let vars = cx.vars(home);
    let uses = &vars.get(name)?.uses;
    let one = *uses.first()?;
    match cx.shape(one) {
        Shape::List => return Some("list".into()),
        Shape::Set => return Some("set".into()),
        // `{ done: 0 }` is an object, not a map.
        Shape::Map if matches!(t.lang, Lang::JavaScript | Lang::TypeScript) => return None,
        Shape::Map => return Some("dict".into()),
        Shape::Text => return Some("str".into()),
        _ => {}
    }
    let walked = uses.iter().any(|u| {
        t.node(*u).role == Role::Iter || t.node(*u).role == Role::Object && {
            let call = cx.up[cx.up[*u as usize] as usize];
            cx.called(call).is_some_and(|c| c.args.last().is_some_and(|a| cx.kind(*a) == Kind::Function) && cx.repeats(*c.args.last().unwrap_or(&0) + 1).first().is_some_and(|r| r.node == call))
        }
    });
    walked.then(|| "list".into())
}

fn first_statement(cx: &Cx) -> u32 {
    let t = cx.t;
    t.tops().into_iter().find(|c| !matches!(cx.kind(*c), Kind::Import | Kind::Literal)).map_or(0, |c| t.node(c).start + 1)
}

impl Cut {
    /// The same cut in the text after `edits`.
    pub fn after(&self, edits: &Edits) -> Cut {
        Cut {
            alone: self.alone.iter().map(|(a, b)| (edits.moved(*a, false), edits.moved(*b, true))).collect(),
            region: (edits.moved(self.region.0, false), edits.moved(self.region.1, true)),
            fixed: true,
            ..self.clone()
        }
    }

    pub fn slice(&self, cx: &Cx) -> Option<Slice> {
        let t = cx.t;
        let mut tree = t.clone();
        let sym = |tree: &mut Tree, s: &str| {
            let at = tree.strings.iter().position(|x| x == s).unwrap_or_else(|| {
                tree.strings.push(s.to_owned());
                tree.strings.len() - 1
            });
            at as u32
        };
        let block = block_of(cx, self.region.0, self.region.1.min(t.node(0).end)).filter(|b| t.children(*b).next().is_some())?;
        let inside = |n: &Node, r: (u32, u32)| n.start >= r.0 && n.end <= r.1 && n.end > n.start;
        let mut statements: Vec<NodeId> = Vec::new();
        for r in &self.alone {
            statements.extend(all_blocks(cx, *r));
        }
        statements.extend(t.children(block).filter(|c| inside(t.node(*c), self.region)));
        if statements.is_empty() {
            return None;
        }
        let function = tree.nodes.len() as NodeId;
        let node = |kind, role| Node { kind, role, op: Op::None, flags: 0, sym: NONE, size: 1, start: self.region.0, end: self.region.1 };
        let name = sym(&mut tree, "<slice>");
        tree.nodes.push(Node { sym: name, ..node(Kind::Function, Role::Child) });
        for (p, ty) in &self.given {
            let sym_p = sym(&mut tree, p);
            let at = tree.nodes.len();
            tree.nodes.push(Node { sym: sym_p, ..node(Kind::Param, Role::Param) });
            if let Some(ty) = ty {
                let s = sym(&mut tree, ty);
                tree.nodes.push(Node { sym: s, ..node(Kind::Type, Role::Type) });
            }
            tree.nodes[at].size = (tree.nodes.len() - at) as u32;
        }
        let body = tree.nodes.len();
        tree.nodes.push(node(Kind::Block, Role::Body));
        let mut moved = Vec::new();
        for s in statements {
            let r = t.subtree(s);
            moved.push((r.clone(), tree.nodes.len() as NodeId));
            tree.nodes.extend_from_slice(&t.nodes[r.start as usize..r.end as usize]);
            let at = tree.nodes.len() - r.len();
            tree.nodes[at].role = Role::Child;
        }
        if !self.read.is_empty() {
            let from = tree.nodes.len();
            tree.nodes.push(node(Kind::Return, Role::Child));
            tree.nodes.push(node(Kind::Tuple, Role::Value));
            for r in &self.read {
                let s = sym(&mut tree, r);
                if self.sized.as_ref() == Some(r) {
                    let length = |s: &mut Tree, name: &str| Node { sym: sym(s, name), size: 2, ..node(Kind::Member, Role::Child) };
                    let member = match t.lang {
                        Lang::JavaScript | Lang::TypeScript => Some(length(&mut tree, if self.fixed { "size" } else { "length" })),
                        Lang::Swift => Some(length(&mut tree, "count")),
                        Lang::CSharp => Some(length(&mut tree, "Count")),
                        Lang::Kotlin => Some(length(&mut tree, "size")),
                        Lang::Python | Lang::Go | Lang::Php => None,
                        _ => {
                            tree.nodes.push(Node { size: 3, ..node(Kind::Call, Role::Child) });
                            let m = length(&mut tree, if t.lang == Lang::Rust { "len" } else { "size" });
                            Some(Node { role: Role::Callee, ..m })
                        }
                    };
                    if let Some(m) = member {
                        tree.nodes.push(m);
                        tree.nodes.push(Node { sym: s, ..node(Kind::Name, Role::Object) });
                    } else {
                        let len = sym(&mut tree, if t.lang == Lang::Php { "count" } else { "len" });
                        tree.nodes.push(Node { size: 3, ..node(Kind::Call, Role::Child) });
                        tree.nodes.push(Node { sym: len, ..node(Kind::Name, Role::Callee) });
                        tree.nodes.push(Node { sym: s, ..node(Kind::Name, Role::Arg) });
                    }
                    continue;
                }
                tree.nodes.push(Node { sym: s, ..node(Kind::Name, Role::Child) });
            }
            let n = (tree.nodes.len() - from) as u32;
            tree.nodes[from].size = n;
            tree.nodes[from + 1].size = n - 1;
        }
        let end = tree.nodes.len();
        tree.nodes[body].size = (end - body) as u32;
        tree.nodes[function as usize].size = end as u32 - function;
        tree.nodes[0].size = end as u32;
        Some(Slice { tree, function, moved })
    }
}

fn all_blocks(cx: &Cx, r: (u32, u32)) -> Option<NodeId> {
    let t = cx.t;
    (0..t.nodes.len() as NodeId).find(|n| {
        let x = t.node(*n);
        x.start == r.0 && x.end == r.1 && matches!(x.kind, Kind::Let | Kind::Assign)
    })
}
