//! Which definition a call lands on, from the types written around it.
//! A name alone does not say: two classes may each have their method, and
//! one name may have several overloads. Where the types say which one a
//! call takes, that one is run. Where they do not, and the types differ
//! between the two functions, the comparison is left undecided.
use crate::interp::enclosing_class;
use crate::params as fn_params;
use crate::text;
use crate::value::V;
use crate::{Given, Side};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use std::collections::{HashMap, HashSet};

/// Languages where a call is settled by the types that stand around it.
fn typed(lang: Lang) -> bool {
    matches!(lang, Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Go | Lang::Rust | Lang::TypeScript)
}

/// Languages where the settled definition is run in place.
pub fn runs(lang: Lang) -> bool {
    matches!(lang, Lang::Cpp | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Go | Lang::Rust)
}

/// The head of a written type: `D1&`, `constD1*` and `ns::D1` are `D1`.
pub fn base_ty(text: &str) -> String {
    let compact: String = text.chars().filter(|c| !c.is_whitespace() && *c != '\'').collect();
    let mut s = compact.as_str();
    loop {
        let before = s;
        for word in ["const", "mut", "readonly", "inout", "ref", "dyn", "impl", "some", "any"] {
            if let Some(rest) = s.strip_prefix(word) {
                if rest.starts_with(|c: char| c.is_uppercase() || matches!(c, '&' | '*' | '[')) {
                    s = rest;
                }
            }
        }
        s = s.trim_start_matches(['&', '*']);
        if s == before {
            break;
        }
    }
    let head = s.split(['<', '(', '[', '{']).next().unwrap_or(s);
    head.rsplit(['.', ':', '\\']).next().unwrap_or(head).trim_end_matches(['&', '*', '?', '!']).to_owned()
}

/// `D1.val` and `D1::val` apart: the class as written, then the name.
fn split_name(full: &str) -> (String, String) {
    match full.rfind(['.', ':']) {
        Some(i) => (full[..i].to_owned(), full[i + 1..].to_owned()),
        None => (String::new(), full.to_owned()),
    }
}

/// One definition of a name: a function, or a method of a class.
#[derive(Clone, Debug)]
pub struct Def {
    pub node: NodeId,
    /// Class that holds it, empty at the top level.
    pub class: String,
    /// Base types of its parameters, the receiver left out.
    pub params: Vec<String>,
    /// Parameters that need an argument.
    pub required: usize,
    pub body: bool,
}

/// Every definition a file holds, by name, and what each class stands under.
#[derive(Clone, Debug, Default)]
pub struct Defs {
    by_name: HashMap<String, Vec<Def>>,
    /// Class name, then the names of its bases.
    bases: HashMap<String, Vec<String>>,
    classes: HashSet<String>,
}

impl Defs {
    pub fn of(tree: &Tree) -> Defs {
        let mut out = Defs::default();
        let mut in_class: HashMap<NodeId, String> = HashMap::new();
        for id in 0..tree.nodes.len() as NodeId {
            if tree.node(id).kind != Kind::Class {
                continue;
            }
            let class = base_ty(tree.name(id));
            if !class.is_empty() {
                out.classes.insert(class.clone());
                out.bases.entry(class.clone()).or_default().extend(
                    tree.with_role(id, Role::Base).map(|b| base_ty(tree.name(b))).filter(|b| !b.is_empty()),
                );
            }
            if let Some(body) = tree.child(id, Role::Body) {
                for child in tree.children(body) {
                    if tree.node(child).kind == Kind::Function {
                        in_class.insert(child, class.clone());
                    }
                }
            }
        }
        for f in tree.functions() {
            let node = *tree.node(f);
            if node.is(flag::CONSTRUCTOR) || node.is(flag::LAMBDA) {
                continue;
            }
            let full = tree.name(f);
            if full.is_empty() {
                continue;
            }
            let (prefix, short) = split_name(full);
            if short.is_empty() {
                continue;
            }
            let class = in_class.get(&f).cloned().unwrap_or_else(|| {
                if tree.lang == Lang::Go || full.contains("::") { base_ty(&prefix) } else { String::new() }
            });
            let (mut params, mut required) = (Vec::new(), 0usize);
            for (i, p) in fn_params(tree, f).into_iter().enumerate() {
                let receiver = i == 0
                    && ((tree.lang == Lang::Go && node.is(flag::METHOD)) || (tree.lang == Lang::Rust && tree.name(p) == "self"));
                if receiver {
                    continue;
                }
                params.push(tree.child(p, Role::Type).map_or_else(String::new, |t| base_ty(tree.name(t))));
                if tree.child(p, Role::Default).is_none() {
                    required += 1;
                }
            }
            out.by_name.entry(short).or_default().push(Def {
                node: f,
                class,
                params,
                required,
                body: tree.child(f, Role::Body).is_some(),
            });
        }
        out
    }

    pub fn count(&self, name: &str) -> usize {
        self.by_name.get(name).map_or(0, Vec::len)
    }

    /// Every class this one stands under, its bases and theirs.
    fn ancestors(&self, class: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut todo = vec![class.to_owned()];
        while let Some(at) = todo.pop() {
            if let Some(list) = self.bases.get(&at) {
                for b in list {
                    if out.insert(b.clone()) {
                        todo.push(b.clone());
                    }
                }
            }
        }
        out
    }
}

/// The declared type a written expression has, as its base name, where a
/// parameter or a typed local says it. `None` where nothing says it.
fn expr_ty(tree: &Tree, func: NodeId, expr: NodeId) -> Option<String> {
    stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || held_ty(tree, func, expr))
}

fn held_ty(tree: &Tree, func: NodeId, expr: NodeId) -> Option<String> {
    let node = *tree.node(expr);
    match node.kind {
        Kind::Name => {
            let name = tree.name(expr);
            if name.is_empty() {
                return None;
            }
            for p in fn_params(tree, func) {
                if tree.name(p) == name {
                    return tree.child(p, Role::Type).map(|t| base_ty(tree.name(t))).filter(|t| !t.is_empty());
                }
            }
            for id in tree.subtree(func) {
                if tree.node(id).kind != Kind::Let {
                    continue;
                }
                if let Some(ty) = tree.child(id, Role::Type) {
                    if tree.with_role(id, Role::Target).any(|t| tree.name(t) == name) {
                        return Some(base_ty(tree.name(ty))).filter(|t| !t.is_empty());
                    }
                }
            }
            None
        }
        Kind::This => enclosing_class(tree, func).map(|c| base_ty(tree.name(c))).filter(|t| !t.is_empty()),
        Kind::Literal => match node.op {
            Op::Int => Some("int".into()),
            Op::Char => Some("char".into()),
            Op::Str => Some("string".into()),
            Op::Bool => Some("bool".into()),
            Op::Float => {
                let last = tree.name(expr).trim().chars().last();
                Some(if matches!(last, Some('f' | 'F')) { "float" } else { "double" }.into())
            }
            _ => None,
        },
        Kind::Cast => tree.child(expr, Role::Type).map(|t| base_ty(tree.name(t))).filter(|t| !t.is_empty()),
        Kind::NamedArg => tree.child(expr, Role::Value).and_then(|v| expr_ty(tree, func, v)),
        Kind::Unary if matches!(node.op, Op::Deref | Op::Ref | Op::RefMut) => {
            tree.child(expr, Role::Value).and_then(|v| expr_ty(tree, func, v))
        }
        Kind::Binary => {
            if node.op.compares() || matches!(node.op, Op::And | Op::Or | Op::Nullish | Op::Xor) {
                return Some("bool".into());
            }
            let left = tree.child(expr, Role::Left).and_then(|v| expr_ty(tree, func, v));
            let right = tree.child(expr, Role::Right).and_then(|v| expr_ty(tree, func, v));
            match (left, right) {
                (Some(a), Some(b)) if a == b => Some(a),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                _ => None,
            }
        }
        _ => None,
    }
}

/// What a call says: the name it calls, the declared type of its receiver
/// where it has one, and those of its arguments.
pub struct Parts {
    pub name: String,
    pub receiver: Option<String>,
    pub args: Vec<Option<String>>,
}

pub fn parts_of(tree: &Tree, func: NodeId, defs: &Defs, call: NodeId) -> Option<Parts> {
    let callee = tree.child(call, Role::Callee)?;
    let (name, receiver) = match tree.node(callee).kind {
        Kind::Name => {
            let (prefix, short) = split_name(tree.name(callee));
            let class = base_ty(&prefix);
            let receiver = (!prefix.is_empty() && defs.classes.contains(&class)).then_some(class);
            (short, receiver)
        }
        Kind::Member => {
            let (_, short) = split_name(tree.name(callee));
            let object = tree.child(callee, Role::Object)?;
            let receiver = expr_ty(tree, func, object).or_else(|| {
                if tree.node(object).kind == Kind::Name {
                    let class = base_ty(tree.name(object));
                    defs.classes.contains(&class).then_some(class)
                } else {
                    None
                }
            });
            (short, receiver)
        }
        _ => return None,
    };
    if name.is_empty() {
        return None;
    }
    let args = tree.with_role(call, Role::Arg).map(|a| expr_ty(tree, func, a)).collect();
    Some(Parts { name, receiver, args })
}

/// The one definition among `scope` that the written argument types pick.
/// Among equals, the definition of `preferred` itself: an override hides
/// the base definition it stands over.
fn pick<'x>(scope: &[&'x Def], args: &[Option<String>], preferred: Option<&str>) -> Option<&'x Def> {
    let exact: Vec<&Def> = scope
        .iter()
        .copied()
        .filter(|d| {
            d.body
                && d.required <= args.len()
                && args.len() <= d.params.len()
                && d.params.iter().zip(args.iter()).all(|(p, a)| a.as_ref().is_some_and(|a| a == p))
        })
        .collect();
    if exact.len() == 1 {
        return exact.first().copied();
    }
    if exact.len() > 1 {
        let own: Vec<&Def> = exact.iter().copied().filter(|d| Some(d.class.as_str()) == preferred).collect();
        return (own.len() == 1).then(|| own[0]);
    }
    let bodies: Vec<&Def> = scope.iter().copied().filter(|d| d.body).collect();
    (scope.len() == 1 && bodies.len() == 1).then(|| bodies[0])
}

/// The definition a call surely lands on in one file: the receiver type
/// or the class around the caller narrows it to one class, the argument
/// types to one overload in it.
pub fn resolve_parts(defs: &Defs, parts: &Parts, enclosing: Option<&str>) -> Option<NodeId> {
    let cands = defs.by_name.get(&parts.name)?;
    if let Some(rt) = &parts.receiver {
        if defs.classes.contains(rt.as_str()) {
            let anc = defs.ancestors(rt);
            let mut scope: Vec<&Def> =
                cands.iter().filter(|d| &d.class == rt || anc.contains(d.class.as_str())).collect();
            if scope.is_empty() {
                scope = cands.iter().collect();
            }
            let node = pick(&scope, &parts.args, Some(rt.as_str()))?.node;
            // A class under the receiver type that writes its own: the
            // call may land there instead.
            let below = cands
                .iter()
                .any(|d| d.body && !d.class.is_empty() && &d.class != rt && defs.ancestors(&d.class).contains(rt.as_str()));
            return (!below).then_some(node);
        }
        // A receiver type this file does not declare: only a lone
        // definition of the name is sure.
        return (cands.len() == 1).then(|| pick(&cands.iter().collect::<Vec<_>>(), &parts.args, None).map(|d| d.node)).flatten();
    }
    let (scope, preferred): (Vec<&Def>, Option<&str>) = match enclosing {
        Some(ec) if cands.iter().any(|d| d.class == ec) => {
            let anc = defs.ancestors(ec);
            (cands.iter().filter(|d| d.class == ec || anc.contains(d.class.as_str())).collect(), Some(ec))
        }
        _ => (cands.iter().filter(|d| d.class.is_empty()).collect(), None),
    };
    if scope.is_empty() {
        return None;
    }
    pick(&scope, &parts.args, preferred).map(|d| d.node)
}

/// The class around a function, as its base name.
fn enclosing_name(tree: &Tree, f: NodeId) -> Option<String> {
    enclosing_class(tree, f).map(|c| base_ty(tree.name(c)))
}

/// One call a function makes, with the definition its types pick, if any:
/// in its own file first, then in the other function's.
struct Fact {
    name: String,
    receiver: Option<String>,
    args: Vec<Option<String>>,
    /// The definition: which of the two files, its node, and its text.
    def: Option<(usize, NodeId, String)>,
}

/// The same definition: the same text, or the same but for the names of
/// its locals, whatever file each side found it in. The class of a method
/// is not part of what it does: two classes may each write it alike.
fn same_def(x: &Fact, y: &Fact, trees: [&Tree; 2]) -> bool {
    let (Some(p), Some(q)) = (&x.def, &y.def) else { return false };
    if p.2 == q.2 {
        return true;
    }
    let sides = [(trees[p.0], p.1), (trees[q.0], q.1)];
    if crate::apart::apart(sides[0], sides[1], &crate::identity(sides[0], sides[1])).none() {
        return true;
    }
    let bodies = [trees[p.0].child(p.1, Role::Body), trees[q.0].child(q.1, Role::Body)];
    match bodies {
        [Some(a), Some(b)] => crate::apart::apart((trees[p.0], a), (trees[q.0], b), &crate::identity((trees[p.0], a), (trees[q.0], b))).none(),
        _ => false,
    }
}

fn facts(tree: &Tree, f: NodeId, sides: [(&Tree, &Defs); 2], at: usize) -> Vec<Fact> {
    let enclosing = enclosing_name(tree, f);
    tree.subtree(f)
        .filter(|n| {
            tree.node(*n).kind == Kind::Call && !tree.node(*n).is(flag::NEW) && !tree.node(*n).is(flag::MACRO)
        })
        .filter_map(|call| {
            let parts = parts_of(tree, f, sides[at].1, call)?;
            // A call to itself by its own name is left to the interpreter.
            if parts.receiver.is_none() && parts.name == tree.name(f) {
                return None;
            }
            let def = [at, 1 - at].into_iter().find_map(|tag| {
                let (other, defs) = sides[tag];
                resolve_parts(defs, &parts, enclosing.as_deref()).map(|node| (tag, node, other.dump(node)))
            });
            Some(Fact { name: parts.name, receiver: parts.receiver, args: parts.args, def })
        })
        .collect()
}

/// `float` or `double`, where a written type is one of the two.
fn width(text: &str) -> Option<&'static str> {
    let mut s = text.trim();
    loop {
        let before = s;
        for word in ["const", "mut", "readonly", "inout", "ref"] {
            if let Some(rest) = s.strip_prefix(word) {
                if rest.starts_with(|c: char| c.is_uppercase() || matches!(c, '&' | '*')) {
                    s = rest.trim_start();
                }
            }
        }
        s = s.trim_start_matches(['&', '*']);
        if s == before {
            break;
        }
    }
    match s.to_ascii_lowercase().as_str() {
        "float" | "f32" | "float32" => Some("float"),
        "double" | "f64" | "float64" => Some("double"),
        _ => None,
    }
}

fn width_of(tree: &Tree, id: NodeId) -> Option<&'static str> {
    tree.child(id, Role::Type).and_then(|t| width(tree.name(t)))
}

/// A `float` literal that a `float` cannot hold exactly.
fn inexact(tree: &Tree, id: NodeId) -> bool {
    matches!(text::literal(Op::Float, tree.name(id), tree.lang, false), Some(V::Float(v)) if v.is_finite() && (v as f32) as f64 != v)
}

/// `float` against `double` on a matched parameter or a return, where a
/// division or an inexact literal lets the rounding differ.
fn float_double(a: Side<'_>, b: Side<'_>, given: &[Given]) -> bool {
    if !typed(a.0.lang) || !typed(b.0.lang) {
        return false;
    }
    let (pa, pb) = (fn_params(a.0, a.1), fn_params(b.0, b.1));
    let mut pair = matches!((width_of(a.0, a.1), width_of(b.0, b.1)), (Some(x), Some(y)) if x != y);
    for (j, g) in given.iter().enumerate() {
        if let Given::By(i) = g {
            let differ = matches!(
                (pa.get(*i).and_then(|p| width_of(a.0, *p)), pb.get(j).and_then(|p| width_of(b.0, *p))),
                (Some(x), Some(y)) if x != y
            );
            pair |= differ;
        }
    }
    pair && [a, b].iter().any(|(tree, f)| {
        tree.subtree(*f).any(|n| {
            let node = tree.node(n);
            (matches!(node.kind, Kind::Binary | Kind::Assign) && node.op == Op::Div)
                || (node.kind == Kind::Literal && node.op == Op::Float && inexact(tree, n))
        })
    })
}

/// Both functions call one name surely, but not the same definition.
pub fn differs(a: Side<'_>, b: Side<'_>) -> bool {
    if !typed(a.0.lang) || !typed(b.0.lang) {
        return false;
    }
    let same_tree = std::ptr::eq(a.0, b.0);
    let da = Defs::of(a.0);
    let db = if same_tree { da.clone() } else { Defs::of(b.0) };
    let refs = [(a.0, &da), (b.0, &db)];
    let trees = [a.0, b.0];
    let (fa, fb) = (facts(a.0, a.1, refs, 0), facts(b.0, b.1, refs, 1));
    fa.iter().any(|x| {
        let many = da.count(&x.name) + if same_tree { 0 } else { db.count(&x.name) };
        many > 1 && fb.iter().filter(|y| y.name == x.name).any(|y| x.def.is_some() && y.def.is_some() && !same_def(x, y, trees))
    })
}

/// Why a comparison must stay undecided: the types around a call differ
/// where the call may not land on the same definition, or `float` faces
/// `double` where the rounding can differ.
pub fn blocked(a: Side<'_>, b: Side<'_>, given: &[Given]) -> Option<&'static str> {
    if float_double(a, b, given) {
        return Some("float against double, where the rounding can differ");
    }
    if !typed(a.0.lang) || !typed(b.0.lang) {
        return None;
    }
    let same_tree = std::ptr::eq(a.0, b.0);
    let da = Defs::of(a.0);
    let db = if same_tree { da.clone() } else { Defs::of(b.0) };
    let refs = [(a.0, &da), (b.0, &db)];
    let trees = [a.0, b.0];
    let (fa, fb) = (facts(a.0, a.1, refs, 0), facts(b.0, b.1, refs, 1));
    for x in &fa {
        let many = da.count(&x.name) + if same_tree { 0 } else { db.count(&x.name) };
        if many <= 1 {
            continue;
        }
        for y in fb.iter().filter(|y| y.name == x.name) {
            if same_def(x, y, trees) {
                continue;
            }
            // Both land surely: each runs the definition its types pick.
            if x.def.is_some() && y.def.is_some() && runs(a.0.lang) && runs(b.0.lang) {
                continue;
            }
            let differ = matches!((&x.receiver, &y.receiver), (Some(p), Some(q)) if p != q)
                || x.args.iter().zip(&y.args).any(|(p, q)| matches!((p, q), (Some(p), Some(q)) if p != q))
                || x.args.len() != y.args.len();
            if differ || x.def.is_some() != y.def.is_some() {
                return Some("a call may land on another definition");
            }
        }
    }
    None
}
