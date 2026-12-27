//! The same statements in several places become one function, called there.
use crate::align::{align, Side};
use crate::call::{above, ending, same_meanings};
use crate::holes::{styled, Values, MOST};
use crate::lang::{facts, Facts};
use crate::import;
use crate::project::{free, words, Project};
use crate::scopes::Scopes;
use crate::view::{bound, indent, line_end, line_start, names, slice, Func};
use crate::Edit;
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};
use std::collections::HashSet;

/// Consecutive statements of one block.
#[derive(Clone)]
pub struct Run<'a> {
    pub text: &'a Text,
    pub nodes: Vec<NodeId>,
    /// They are all of a function.
    pub whole: bool,
}

/// Most values a helper receives, and gives.
const INPUTS: usize = 5;
const OUTPUTS: usize = 3;

impl<'a> Run<'a> {
    /// The statements written on these lines.
    pub fn at_lines(text: &'a Text, lines: (u32, u32)) -> Option<Self> {
        // At the top of a file they belong to no function.
        let nodes = text.statements(lines)?;
        let in_function = text.tree.node(text.parents[nodes[0] as usize]).kind == Kind::Block;
        (in_function && nodes.len() > 1).then_some(Self { whole: false, text, nodes })
    }

    pub fn of(f: &Func<'a>) -> Self {
        let tree = &f.text.tree;
        let doc = |n: NodeId| tree.node(n).kind == Kind::Literal && tree.node(n).op == Op::Str;
        let nodes = tree.children(f.body).filter(|n| tree.lang != Lang::Python || !doc(*n)).collect();
        Self { whole: true, text: f.text, nodes }
    }

    fn span(&self) -> (usize, usize) {
        let tree = &self.text.tree;
        let source = &self.text.source;
        let start = tree.node(self.nodes[0]).start as usize;
        let end = tree.node(self.nodes[self.nodes.len() - 1]).end as usize;
        let line = line_start(source, start);
        let start = line + (source[line..].len() - source[line..].trim_start().len());
        let rest = &source[end..line_end(source, end)];
        // The mark that ends the statement, and what a tree leaves out.
        let close = rest.trim_end();
        let mark = close.len() - close.trim_start_matches([')', ';', ',', '}', ']']).len();
        let said = close[mark..].trim_start();
        let tail = if said.is_empty() || said.starts_with(facts(tree.lang).comment) { close.len() } else { mark };
        (start.min(tree.node(self.nodes[0]).start as usize), end + tail)
    }

    pub fn meets(&self, other: &Run) -> bool {
        self.text.path == other.text.path && self.span().0 < other.span().1 && other.span().0 < self.span().1
    }

    pub fn lines(&self) -> usize {
        let (start, end) = self.span();
        self.text.source[start..end].lines().count()
    }

    fn cut(&self, from: usize, n: usize) -> Self {
        Self { nodes: self.nodes[from..from + n].to_vec(), whole: false, text: self.text }
    }

    /// Which statements could be elsewhere.
    fn moves(&self) -> Vec<bool> {
        let tree = &self.text.tree;
        let body = self.functions().first().and_then(|f| tree.child(*f, Role::Body));
        let last = body.and_then(|b| tree.children(b).last());
        (0..self.nodes.len())
            .map(|i| {
                let alone = self.cut(i, 1);
                leaves(&alone).is_ok() && (!has_return(&alone) || last == Some(self.nodes[i]))
            })
            .collect()
    }

    fn range(&self) -> (NodeId, NodeId) {
        let last = self.nodes[self.nodes.len() - 1];
        (self.nodes[0], last + self.text.tree.node(last).size)
    }

    fn all(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().flat_map(|n| self.text.tree.subtree(*n))
    }

    /// What is around it, nearest first.
    fn around(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut at = self.text.parents[self.nodes[0] as usize];
        while at != NONE {
            out.push(at);
            at = self.text.parents[at as usize];
        }
        out
    }

    fn functions(&self) -> Vec<NodeId> {
        self.around().into_iter().filter(|n| self.text.tree.node(*n).kind == Kind::Function).collect()
    }
}

pub struct Extracted {
    pub edits: Vec<Edit>,
    pub how: String,
    pub name: String,
}

/// The longest stretch the two have in common.
pub fn common<'a>(a: &Run<'a>, b: &Run<'a>) -> Option<(Run<'a>, Run<'a>)> {
    if a.functions().is_empty() || b.functions().is_empty() {
        return None;
    }
    let known = (bindings(a), bindings(b));
    if a.whole {
        return similar(a, b, &known).then(|| (a.clone(), b.clone()));
    }
    let (ma, mb) = (a.moves(), b.moves());
    // By the code in them: one block may be worth more than three statements.
    let size = |i: usize, n: usize| a.nodes[i..i + n].iter().map(|id| a.text.tree.node(*id).size).sum::<u32>();
    let mut best = (0, 0, 0);
    for i in 0..a.nodes.len() {
        for j in 0..b.nodes.len() {
            let most = (a.nodes.len() - i).min(b.nodes.len() - j);
            let mut n = 0;
            while n < most && ma[i + n] && mb[j + n] && similar(&a.cut(i, n + 1), &b.cut(j, n + 1), &known) {
                n += 1;
            }
            if size(i, n) > size(best.1, best.0) {
                best = (n, i, j);
            }
        }
    }
    let (n, i, j) = best;
    (n > 0).then(|| (a.cut(i, n), b.cut(j, n)))
}

/// The same stretch in one more place.
pub fn again<'a>(base: &Run<'a>, r: &Run<'a>) -> Option<Run<'a>> {
    let n = base.nodes.len();
    let known = (bindings(base), bindings(r));
    if base.whole {
        return similar(base, r, &known).then(|| r.clone());
    }
    let moves = r.moves();
    (0..(r.nodes.len() + 1).saturating_sub(n))
        .find(|i| moves[*i..i + n].iter().all(|m| *m) && similar(base, &r.cut(*i, n), &known))
        .map(|i| r.cut(i, n))
}

/// `known`: the variables of the functions around each.
fn similar(a: &Run, b: &Run, (ba, bb): &(HashSet<String>, HashSet<String>)) -> bool {
    let x = Side { text: a.text, roots: &a.nodes, bound: ba, own: "" };
    let y = Side { text: b.text, roots: &b.nodes, bound: bb, own: "" };
    align(x, y).is_some_and(|al| Values::new(a.text).fits(&al.holes, b.text))
}

fn bindings(r: &Run) -> HashSet<String> {
    let f = r.functions();
    f.first().map_or_else(HashSet::new, |_| bound(r.text, &f))
}

pub fn declared(facts: &Facts, name: &str, ty: &str) -> String {
    let spaced = if ty.ends_with(['*', '&']) { facts.param.replace("{type} ", "{type}") } else { facts.param.to_owned() };
    spaced.replace("{name}", name).replace("{type}", ty)
}

pub fn extract(project: &Project, runs: &[Run], title: &str) -> Result<Extracted, String> {
    let base = &runs[0];
    let (text, tree) = (base.text, &base.text.tree);
    let (lang, facts) = (tree.lang, facts(tree.lang));
    let source = &text.source;
    let away = |r: &Run| r.text.path != text.path;
    let across = runs.iter().any(away);
    // Where the function goes: the innermost place that sees all of them.
    let script = matches!(lang, Lang::JavaScript | Lang::TypeScript);
    let around: Vec<Vec<NodeId>> = runs.iter().map(Run::around).collect();
    let host = *around[0]
        .iter()
        .find(|h| {
            let n = tree.node(**h);
            let holds = n.kind == Kind::Module || !across && n.kind == Kind::Block && (script || class_of(text, **h).is_some() || rspec(text, **h));
            holds && around.iter().all(|a| a.contains(h))
        })
        .ok_or("they are in two files")?;
    let class = class_of(text, host).filter(|c| tree.node(*c).op != Op::Namespace || lang == Lang::Ruby);
    // Only what the trait has.
    let is_trait = |c: NodeId| {
        let start = tree.node(c).start as usize;
        words(source[start..tree.node(host).start as usize].split(" where").next().unwrap_or("")).any(|w| w == "for")
    };
    if lang == Lang::Rust && class.is_some_and(is_trait) {
        return Err("only the functions of its trait may be there".into());
    }
    // A class written in another one has not its methods.
    if class.is_some() && runs.iter().any(|r| r.around().into_iter().find(|n| r.text.tree.node(*n).kind == Kind::Class && r.text.tree.node(*n).op != Op::Namespace) != class.filter(|c| tree.node(*c).op != Op::Namespace)) {
        return Err("they belong to two classes".into());
    }
    if lang == Lang::CSharp && class.is_none() {
        return Err("they belong to two classes".into());
    }

    // The functions between each run and that place.
    let inner: Vec<Vec<NodeId>> =
        runs.iter().map(|r| r.functions().into_iter().filter(|f| *f > host).collect()).collect();
    if inner.iter().any(Vec::is_empty) {
        return Err("it is not in a function".into());
    }
    let bounds: Vec<HashSet<String>> = runs.iter().zip(&inner).map(|(r, f)| bound(r.text, f)).collect();
    let side = |i: usize| Side { text: runs[i].text, roots: &runs[i].nodes, bound: &bounds[i], own: "" };
    let mut values = Values::new(text);
    let mut called = Vec::new();
    for (i, other) in runs.iter().enumerate().skip(1) {
        let al = align(side(0), side(i)).ok_or("the statements differ")?;
        if !values.fits(&al.holes, other.text) {
            return Err(format!("more than {MOST} values differ"));
        }
        values.add(al.holes.clone(), other.text);
        if facts.typed {
            values.typed(&al.holes, |x| project.value(text, &inner[0], x, 6), |y| project.value(other.text, &inner[i], y, 6));
        }
        called.push(al.names);
        let of = |r: &Run| { let (start, end) = r.span(); r.text.source[start..end].to_owned() };
        crate::call::remarks(facts.comment, &of(base), &of(other))?;
    }
    leaves(base)?;
    let named = |n: NodeId| tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).to_ascii_uppercase().contains("UNUSED"));
    let set = |n: NodeId| matches!(tree.node(n).kind, Kind::Let | Kind::Assign) && values.places().any(|p| text.parents[p as usize] == n);
    if !base.whole && base.nodes.iter().all(|n| tree.node(*n).kind == Kind::Call && named(*n) || base.nodes.len() == 1 && set(*n)) {
        return Err("a function would say no more than that".into());
    }
    for r in runs {
        surroundings(r, host)?;
    }
    if lang == Lang::Cpp && runs.iter().zip(&inner).any(|(r, f)| r.text.tree.name(f[f.len() - 1]).contains(['.', ':']) || r.text.tree.node(f[f.len() - 1]).is(flag::METHOD)) {
        // Nothing here tells a member from a function.
        for name in free(text, &base.nodes, &bounds[0]) {
            let shouted = !name.contains(char::is_lowercase);
            let declared = project.named(&name).any(|(u, f)| *u.path == *text.path && !f.path.contains('.')) || tree.children(0).any(|c| tree.name(c) == name);
            let typed = name.starts_with(char::is_uppercase) && project.named(&name).next().is_none() || matches!(&*name, "std" | "size_t" | "bool" | "int" | "auto" | "const" | "char" | "float" | "double");
            if !shouted && !declared && !typed {
                return Err(format!("`{name}` may belong to its object"));
            }
        }
    }
    if matches!(lang, Lang::C | Lang::Cpp) {
        // It may be included twice.
        let guarded = ["#pragma once", "#ifndef", "# ifndef"].iter().any(|g| source.contains(g));
        if text.path.rsplit('.').next().is_some_and(|e| e.starts_with('h')) && !guarded {
            return Err("its file is included, perhaps more than once".into());
        }
        // `Installer installer;` acts until the function ends.
        if let Some(n) = base.nodes.iter().filter(|_| lang == Lang::Cpp).find_map(|id| {
            let named = tree.child(*id, Role::Target).filter(|_| tree.node(*id).kind == Kind::Let)?;
            let ty = tree.child(*id, Role::Type).map(|t| tree.name(t))?;
            let name = tree.name(named);
            let used = base.all().any(|k| k != named && tree.node(k).kind == Kind::Name && tree.name(k) == name);
            (!used && !plain(ty) && ty != "auto").then_some(name)
        }) {
            return Err(format!("`{n}` acts until the end of the function"));
        }
        // `TEST_GROUP(name) { Detector* detector; … }`: what each `TEST(name, …)` has.
        if words(tree.name(inner[0][inner[0].len() - 1])).next().is_some_and(shouted) {
            let top: HashSet<&str> = tree.children(0).map(|c| tree.name(c)).chain(tree.children(0).filter_map(|c| tree.child(c, Role::Target)).map(|t| tree.name(t))).collect();
            let known: HashSet<String> = tree.functions().map(|f| tree.name(f).to_owned()).chain(bound(text, &[0])).collect();
            if let Some(n) = free(text, &base.nodes, &bounds[0]).into_iter().filter(|n| known.contains(n) && !top.contains(n.as_str())).min() {
                return Err(format!("`{n}` may belong to its object"));
            }
        }
        for r in runs {
            macros(project, r)?;
        }
        for (r, f) in runs.iter().zip(&inner) {
            let (start, end) = r.span();
            if r.text.source[start..end].lines().any(|l| l.trim_start().starts_with("#")) {
                return Err("a part of it is only built sometimes".into());
            }
            // `TEST_XML(name, "<node/>") { … }` gives `doc`.
            let outer = r.text.tree.node(f[f.len() - 1]);
            let body = r.text.tree.child(f[f.len() - 1], Role::Body).map_or(outer.end, |b| r.text.tree.node(b).start);
            let head = &r.text.source[outer.start as usize..body as usize];
            let mut given = HashSet::new();
            words(head).filter(|w| shouted(w)).for_each(|w| spread(project, w, &mut given));
            if let Some(name) = free(r.text, &r.nodes, &bindings(r)).into_iter().find(|n| given.contains(n) && !shouted(n) && !tree.children(0).any(|c| tree.name(c) == n) && project.named(n).next().is_none()) {
                return Err(format!("a macro gives `{name}`"));
            }
        }
        for p in values.places() {
            if tree.node(p).op == Op::Str && beside_text(text, p) {
                return Err("what differs is a part of a text".into());
            }
            let call = text.parents[p as usize];
            let k = tree.with_role(call, Role::Arg).position(|a| a == p);
            if let (Kind::Call, Some(k)) = (tree.node(call).kind, k) {
                if pasted(project, tree.child(call, Role::Callee).map_or("", |c| tree.name(c)), k, 4) {
                    return Err("a macro joins what differs to a word".into());
                }
            }
        }
        // `char s[] = "…"` takes a text, not a pointer to one.
        let array = |n: NodeId| tree.node(n).kind == Kind::Let && tree.child(n, Role::Type).is_some_and(|t| tree.name(t).contains('['));
        if values.places().any(|p| array(text.parents[p as usize])) {
            return Err("what differs fills an array".into());
        }
    }
    if lang == Lang::Rust && !base.whole {
        for id in base.all().filter(|n| tree.node(*n).kind == Kind::Call && tree.node(*n).is(flag::MACRO)) {
            let name = tree.child(id, Role::Callee).map_or("", |c| tree.name(c)).trim_end_matches('!');
            let returns = project.holding(name).any(|path| project.text(path).as_ref().as_ref().is_some_and(|t| {
                let rules = format!("macro_rules! {name}");
                t.source.match_indices(&rules).any(|(i, _)| words(t.source[i..].split("\n}").next().unwrap_or("")).any(|w| w == "return"))
            }));
            if returns {
                return Err(format!("the macro {name} may leave the function"));
            }
        }
    }
    if across {
        let names = free(text, &base.nodes, &bounds[0]);
        // PHP converts what it is given, or not; Go may leave the file out.
        let strict = |r: &Run| r.text.source.contains("strict_types=1");
        if lang == Lang::Php && runs.iter().any(|r| strict(r) != strict(base)) || lang == Lang::Go && source.contains("//go:build") {
            return Err("the two files are not built the same".into());
        }
        for r in runs.iter().filter(|r| away(r)) {
            same_meanings(project, text, r.text, &names)?;
        }
    }
    if lang == Lang::Ruby && runs.iter().zip(&inner).any(|(r, f)| !own_object(r.text, f[0])) {
        return Err("a block may run on another object".into());
    }

    // What it needs and what it gives, in the words of each run.
    let mut inputs: Vec<String> = Vec::new();
    let mut outputs: Vec<String> = Vec::new();
    // Which of the outputs each place reads.
    let mut wanted: Vec<Vec<String>> = Vec::new();
    // What the first sets without having declared it.
    let mut bare: Vec<String> = Vec::new();
    for (r, functions) in runs.iter().zip(&inner) {
        let (needs, gives, set) = flow(r, functions);
        let first = std::ptr::eq(r, base);
        if first { bare = set; }
        let back = |n: &String| {
            if first { return n.clone(); }
            let i = runs.iter().position(|x| std::ptr::eq(x, r)).unwrap_or(1) - 1;
            called[i].iter().find(|(_, theirs)| *theirs == n).map_or(n.clone(), |(ours, _)| ours.clone())
        };
        for n in needs.iter().map(back) {
            if !inputs.contains(&n) { inputs.push(n); }
        }
        wanted.push(gives.iter().map(back).collect());
        for n in gives.iter().map(back) {
            if !outputs.contains(&n) { outputs.push(n); }
        }
    }
    let ends = tree.node(base.nodes[base.nodes.len() - 1]).kind == Kind::Return;
    if !base.whole && has_return(base) {
        // The end of a function can be moved with what it returns.
        let last = |r: &Run, f: &[NodeId]| {
            let body = r.text.tree.child(f[0], Role::Body);
            body.is_some_and(|b| r.text.parents[r.nodes[0] as usize] == b
                && r.text.tree.children(b).last() == r.nodes.last().copied())
        };
        if !ends || !runs.iter().zip(&inner).all(|(r, f)| last(r, f)) {
            return Err("it returns from the function around it".into());
        }
    }
    let returns = has_return(base);
    if returns {
        outputs.clear();
    }
    if outputs.len() > OUTPUTS || outputs.len() > 1 && facts.tuple.is_none() {
        return Err(format!("it gives {} values", outputs.len()));
    }
    let taken: Vec<String> = bounds.iter().flatten().cloned()
        .chain(base.all().filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n).to_owned())).collect();
    let mut holes = values.parameters(project, &taken)?;
    if matches!(lang, Lang::C | Lang::Cpp) {
        for hole in holes.iter_mut().filter(|h| h.ty.as_deref() == Some("int")) {
            for place in &hole.places {
                // `i < 40` where `i` is unsigned: compared to an `int`, the compiler warns.
                let above = text.parents[*place as usize];
                let side = if tree.node(*place).role == Role::Left { Role::Right } else { Role::Left };
                if let Some(o) = tree.child(above, side).filter(|_| tree.node(above).kind == Kind::Binary) {
                    let ty = project.value(text, &inner[0], o, 6).ok_or("the type of a value that differs is not known")?;
                    hole.ty = Some(ty);
                }
            }
        }
    }
    // `text = "a"` at the start of a test: `text` itself is what is given.
    let mut gone: Vec<(usize, usize, String)> = Vec::new();
    for hole in holes.iter_mut().filter(|h| h.places.len() == 1) {
        let set = text.parents[hole.places[0] as usize];
        let stands = base.nodes[..base.nodes.len() - 1].contains(&set) || base.whole && base.nodes.contains(&text.parents[set as usize]);
        let n = tree.node(set);
        let Some(target) = tree.child(set, Role::Target).filter(|t| stands && tree.node(*t).kind == Kind::Name && matches!(n.kind, Kind::Let | Kind::Assign) && n.op == Op::None) else { continue };
        let name = tree.name(target).to_owned();
        let first = base.all().find(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name) == Some(target);
        let (start, end) = (line_start(source, n.start as usize), line_end(source, n.end as usize));
        let alone = source[start..n.start as usize].trim().is_empty() && source[n.end as usize..end].trim().trim_end_matches(';').is_empty();
        let before = source[start..tree.node(target).start as usize].trim();
        // The star of a pointer is not in its type.
        let written = if matches!(lang, Lang::C | Lang::Cpp) { Some(before) } else { tree.child(set, Role::Type).map(|t| slice(text, t)) };
        let packed = |t: &str| t.split_whitespace().collect::<String>();
        let typed = !facts.typed || written.is_none_or(|t| matches!(t, "var" | "auto") || hole.ty.as_deref().is_some_and(|own| packed(own) == packed(t)))
            && !words(before).any(|w| matches!(w, "mut" | "static" | "volatile"));
        if first && alone && typed && !inputs.contains(&name) && !bare.contains(&name) && end < base.span().1 {
            hole.name = name;
            gone.push((start, end, String::new()));
        }
    }

    // `On("Test_One", …)` in Test_One: what is called may look for the caller by this name.
    if lang == Lang::Go && runs.iter().zip(&inner).enumerate().any(|(i, (r, f))| holes.iter().any(|h| h.values[i].trim_matches('"') == r.text.tree.name(f[f.len() - 1]))) {
        return Err("it says the name of its function".into());
    }

    // A closure of PHP only sees what its `use` lists.
    let closed = |id: NodeId| {
        let mut at = id;
        while !base.nodes.contains(&at) && at != NONE {
            if tree.node(at).kind == Kind::Function && !slice(text, at).trim_start_matches("static ").starts_with("fn") {
                return true;
            }
            at = text.parents[at as usize];
        }
        false
    };
    if lang == Lang::Php && holes.iter().flat_map(|h| &h.places).any(|p| closed(*p)) {
        return Err("what differs is inside of a closure".into());
    }

    // Types that only what is around it knows: declared in the function, or its parameters.
    let mut near: HashSet<&str> = HashSet::new();
    for (r, f) in runs.iter().zip(&inner) {
        let tree = &r.text.tree;
        let (from, to) = r.range();
        near.extend(tree.subtree(f[f.len() - 1]).filter(|id| !(from..to).contains(id) && tree.node(*id).kind == Kind::Class).map(|id| tree.name(id)));
        // An `import` in a function binds there only.
        near.extend(tree.subtree(f[f.len() - 1]).filter(|id| !(from..to).contains(id) && matches!(tree.node(*id).kind, Kind::Import | Kind::ImportName)).filter_map(|id| {
            let alias = tree.child(id, Role::Target).map(|a| tree.name(a));
            // `import os.path` binds `os`.
            alias.or_else(|| words(tree.name(id)).next())
        }));
        near.extend(r.around().into_iter().filter(|n| *n > host).flat_map(|n| tree.with_role(n, Role::TypeParam)).map(|id| tree.name(id)));
    }
    if lang == Lang::Rust && class.is_none() {
        near.insert("Self");
    }
    let local = |code: &str| words(code).any(|w| near.contains(w));
    if runs.iter().any(|r| r.all().any(|id| matches!(r.text.tree.node(id).kind, Kind::Type | Kind::Name | Kind::Member) && local(slice(r.text, id)))) {
        return Err("it uses a type of the function around it".into());
    }

    // `for (const type of […]) { it('…', () => { … type … }) }`
    if script {
        for ((r, f), known) in runs.iter().zip(&inner).zip(&bounds) {
            let top = r.around().into_iter().rfind(|n| *n > host).unwrap_or(f[f.len() - 1]);
            let near = bound(r.text, &[top]);
            if let Some(n) = free(r.text, &r.nodes, known).into_iter().filter(|n| near.contains(n)).min() {
                return Err(format!("it uses `{n}` of the block around the function"));
            }
        }
    }

    // The object, when the statements use it.
    let me = receiver(text, inner[0][inner[0].len() - 1], class.is_some());
    let method = class.is_some() || rspec(text, host);
    // PHP writes `self::` where there is no object.
    let this = |n: NodeId| tree.node(n).kind == Kind::This && (lang != Lang::Php || slice(text, n) == "$this");
    let object = match &me {
        Some(name) => inputs.contains(name) || base.all().any(|n| this(n) && lang != Lang::Python),
        // C# does not write it.
        None if lang == Lang::CSharp => !inner.iter().zip(runs).any(|(f, r)| r.text.tree.node(f[f.len() - 1]).is(flag::STATIC)),
        None => base.all().any(|n| this(n) || tree.node(n).kind == Kind::Super),
    };
    if base.all().any(|n| CALLERS.contains(&tree.name(n))) {
        return Err("it looks at who calls it".into());
    }
    if base.all().any(|n| tree.node(n).kind == Kind::Super || tree.node(n).kind == Kind::Name && matches!(tree.name(n), "arguments" | "super")) {
        return Err("it depends on the function around it".into());
    }
    inputs.retain(|n| Some(n) != me.as_ref());
    for (i, r) in runs.iter().enumerate() {
        let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        if let Some(n) = inputs.iter().chain(&outputs).find(|n| meanwhile(r, &inner[i], &own(n))) {
            return Err(format!("another function changes or reads `{n}` meanwhile"));
        }
    }
    if object && class.is_none() && !(lang == Lang::Go || rspec(text, host)) {
        return Err("it needs an object it is not given".into());
    }
    // A copy of the variable would be changed, or outlive it.
    let address = |n: NodeId| {
        matches!(tree.node(n).op, Op::Ref | Op::RefMut) && matches!(lang, Lang::C | Lang::Cpp | Lang::Go)
            && tree.child(n, Role::Value).is_some_and(|v| {
                tree.subtree(v).any(|k| tree.node(k).kind == Kind::Name && (inputs.iter().any(|i| i == tree.name(k)) || outputs.iter().any(|o| o == tree.name(k))))
            })
    };
    if !base.whole && base.all().any(address) {
        return Err("it takes the address of a variable".into());
    }
    // Only a constructor may write some fields, and the compiler looks there for the others.
    let built = inner.iter().zip(runs).any(|(f, r)| r.text.tree.node(f[f.len() - 1]).is(flag::CONSTRUCTOR));
    let own = |n: NodeId| {
        let writes = tree.node(n).role == Role::Target;
        writes && (tree.node(n).kind == Kind::Member || tree.node(n).kind == Kind::Name && !bounds[0].contains(tree.name(n)))
    };
    if built && matches!(lang, Lang::CSharp | Lang::TypeScript | Lang::Cpp) && base.all().any(own) {
        return Err("a constructor sets its fields itself".into());
    }
    // `use (&$seen)`: what is written there is for who gave it.
    if lang == Lang::Php {
        for (i, r) in runs.iter().enumerate() {
            let around = slice(r.text, inner[i][inner[i].len() - 1]);
            let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
            if let Some(n) = inputs.iter().find(|n| around.match_indices(&format!("&${}", own(n))).any(|(at, m)| !around[at + m.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))) {
                return Err(format!("`{n}` is a reference"));
            }
        }
    }
    // An array of PHP is given as a copy.
    if lang == Lang::Php && runs.iter().zip(&inner).any(|(r, f)| filled(r, f[0], &outputs)) {
        return Err("it changes an array in place".into());
    }
    if inputs.len() + holes.len() > INPUTS.max(if base.whole { 8 } else { 0 }) {
        return Err(format!("it needs {} values", inputs.len() + holes.len()));
    }

    // Types, where they must be written.
    let mut params = Vec::new();
    // Rust: how each value is lent.
    let mut lent = vec![""; inputs.len()];
    for (k, n) in inputs.iter().enumerate() {
        params.push(if facts.typed || lang == Lang::Php {
            let ty = |i: usize| {
                let own = if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                project.type_of(runs[i].text, &inner[i], &own)
            };
            let first = ty(0);
            if (1..runs.len()).any(|i| ty(i) != first) {
                return Err(format!("`{n}` has two types"));
            }
            // A `struct` is given as a copy: what its methods change is lost.
            if let Some(t) = first.as_ref().filter(|_| lang == Lang::CSharp && !base.whole) {
                let is_struct = |ty: &str| project.class(ty).is_some_and(|(u, c)| {
                    project.text(&u.path).as_ref().as_ref().is_some_and(|t| words(slice(t, c.node).split('{').next().unwrap_or("")).any(|w| w == "struct"))
                });
                let used = base.all().any(|id| tree.node(id).kind == Kind::Member && tree.child(id, Role::Object).is_some_and(|o| tree.name(o) == n) && tree.node(id).role == Role::Callee);
                if used && words(t).last().is_some_and(is_struct) {
                    return Err(format!("a copy of `{n}` would change, not `{n}`"));
                }
            }
            match first {
                // Copied, it would be another object; some cannot be.
                Some(t) if !base.whole && lang == Lang::Cpp && !plain(&t) => {
                    outputs.retain(|o| o != n);
                    wanted.iter_mut().for_each(|w| w.retain(|o| o != n));
                    declared(facts, n, &format!("{t} &"))
                }
                Some(t) if !base.whole && facts.typed && changed(base, n) && !t.contains('*') && !t.contains('&') => {
                    return Err(format!("it changes `{n}`"));
                }
                Some(t) if !base.whole && matches!(lang, Lang::Go | Lang::C | Lang::Cpp) && pointed(text, inner[0][inner[0].len() - 1], n, &t) => {
                    return Err(format!("something else holds `{n}`: a copy would not follow"));
                }
                Some(t) if !base.whole && lang == Lang::Rust && !t.starts_with('&') && !simple(&t) => {
                    let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                    let changes: Vec<bool> = (0..runs.len()).map(|i| changeable(runs[i].text, &inner[i], &own(i))).collect();
                    if !only_seen(base, n) || changes.iter().any(|c| *c != changes[0]) {
                        return Err(format!("it takes `{n}` away"));
                    }
                    lent[k] = if changes[0] { "&mut " } else { "&" };
                    declared(facts, n, &format!("{}{t}", lent[k]))
                }
                Some(t) => declared(facts, &variable(lang, n), &t),
                None if facts.typed => return Err(format!("the type of `{n}` is not written")),
                None => variable(lang, n),
            }
        } else {
            variable(lang, n)
        });
    }
    for hole in &holes {
        params.push(hole.written(facts)?);
    }
    let waits = base.all().any(|n| tree.node(n).op == Op::Await && outside_function(base, n));
    let owner = inner[0][0];
    let result = if returns {
        let ty = |i: usize| runs[i].text.tree.child(inner[i][0], Role::Type).map(|t| slice(runs[i].text, t).to_owned());
        if (1..runs.len()).any(|i| ty(i) != ty(0)) {
            return Err("they return different types".into());
        }
        if ty(0).is_none() && facts.typed && lang != Lang::TypeScript {
            return Err("the type of what it returns is not written".into());
        }
        ty(0)
    } else {
        let types: Vec<Option<String>> = outputs.iter().map(|n| project.type_of(text, &inner[0], n)).collect();
        let needed = facts.typed && lang != Lang::TypeScript;
        if needed && types.iter().any(Option::is_none) {
            return Err("the type of what it gives is not written".into());
        }
        match (needed, types.len()) {
            (false, _) | (_, 0) => None,
            (_, 1) => types.into_iter().next().flatten(),
            _ => Some(format!("({})", types.into_iter().flatten().collect::<Vec<_>>().join(", "))),
        }
    };
    let whole_async = base.whole && tree.node(owner).is(flag::ASYNC);
    let asynchronous = waits || whole_async;
    if asynchronous && !script && lang != Lang::Python && !base.whole {
        return Err("it waits".into());
    }

    if local(&params.join(" ")) || result.as_deref().is_some_and(local) {
        return Err("it uses a type of the function around it".into());
    }
    // `'a` belongs to the function that declares it.
    if lang == Lang::Rust && (params.iter().chain(&result)).any(|t| t.replace("'static", "").contains('\'')) {
        return Err("it borrows for as long as the function around it says".into());
    }
    // An object of C++ made there may be one that is never copied.
    if lang == Lang::Cpp && !returns {
        let kept = |t: &str| plain(t) || words(t).any(|w| w == "std");
        if result.as_deref().is_some_and(|t| !kept(t)) {
            return Err("what it gives may not be copied".into());
        }
    }
    // `ASSERT_EQ` of googletest returns nothing.
    if lang == Lang::Cpp && result.as_deref().is_some_and(|t| t != "void") && base.all().any(|n| tree.name(n).starts_with("ASSERT_")) {
        return Err("a check in it returns nothing".into());
    }
    // Set there, declared outside: the function declares its own.
    let mut declares: Vec<(usize, usize, String)> = Vec::new();
    for n in bare.iter().filter(|n| !inputs.contains(n)) {
        if !(script || matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp)) {
            return Err(format!("it sets `{n}`, declared outside of it"));
        }
        let word = if script { "let ".into() } else {
            format!("{} ", project.type_of(text, &inner[0], n).ok_or_else(|| format!("the type of `{n}` is not written"))?)
        };
        // Nothing would use what the function around still declares.
        let left = |i: usize| {
            let own = if i == 0 { n } else { called[i - 1].get(n).unwrap_or(n) };
            let tree = &runs[i].text.tree;
            tree.subtree(inner[i][inner[i].len() - 1]).any(|id| {
                tree.node(id).kind == Kind::Name && tree.name(id) == own && tree.node(runs[i].text.parents[id as usize]).kind != Kind::Let
                    && !runs.iter().any(|r| r.text.path == runs[i].text.path && (r.range().0..r.range().1).contains(&id))
            })
        };
        if matches!(lang, Lang::C | Lang::Cpp) && !outputs.contains(n) && !(0..runs.len()).all(left) {
            return Err(format!("nothing would use `{n}` any more"));
        }
        let first = base.all().find(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == n);
        let sets = |id: &NodeId| tree.node(*id).kind == Kind::Assign && tree.node(*id).op == Op::None && tree.child(*id, Role::Target) == first;
        match base.nodes.iter().copied().find(sets) {
            Some(at) => declares.push((tree.node(at).start as usize, tree.node(at).start as usize, word)),
            None => {
                let at = base.span().0;
                declares.push((at, at, format!("{word}{n};\n{}", indent(source, at))));
            }
        }
    }

    // The name, the body, the calls.
    let name = helper(project, runs, title, &outputs, host);
    let at = {
        let child = tree.children(host).find(|c| tree.subtree(*c).contains(&base.nodes[0])).unwrap_or(base.nodes[0]);
        let first = runs.iter().filter(|r| !away(r)).map(|r| r.span().0).min().unwrap_or(0);
        let child = tree.children(host).find(|c| (tree.node(*c).start as usize..tree.node(*c).end as usize).contains(&first)).unwrap_or(child);
        if matches!(lang, Lang::C | Lang::Cpp) && class.is_none() {
            // Next to the first one: in its namespace, below what its file includes.
            let f = runs.iter().zip(&inner).filter(|(r, _)| !away(r)).map(|(_, f)| f[f.len() - 1]).min().unwrap_or(child);
            let up = text.parents[f as usize];
            if around.iter().any(|a| !a.contains(&up)) {
                return Err("they are not in one namespace".into());
            }
            let mut at = above(source, line_start(source, tree.node(f).start as usize));
            // `END_TEST` belongs to the one before.
            while shouted(source[at..line_end(source, at)].trim()) {
                at = line_end(source, at);
                while at < source.len() && source[at..line_end(source, at)].trim().is_empty() { at = line_end(source, at); }
            }
            at
        } else {
            above(source, line_start(source, tree.node(child).start as usize))
        }
    };
    let outer = {
        let mut i = at;
        while source[i..line_end(source, i)].trim().is_empty() && i < source.len() { i = line_end(source, i); }
        indent(source, i).to_owned()
    };
    let (from, to) = base.span();
    let inside = indent(source, from).to_owned();
    let unit = step(text, owner).unwrap_or_else(|| unit(source));
    let deep = format!("{outer}{unit}");
    let mut code = String::new();
    let mut last = line_start(source, from);
    let holes_of = |h: &crate::holes::Hole| h.places.iter().map(|p| (tree.node(*p).start as usize, tree.node(*p).end as usize, h.at(text, *p, facts))).collect::<Vec<_>>();
    let mut changes: Vec<_> = declares.into_iter().chain(holes.iter().flat_map(holes_of)).filter(|c| !gone.iter().any(|g| g.0 <= c.0 && c.1 <= g.1)).collect();
    changes.extend(gone);
    // A tree may hold the end of a line before its start: `a if b`.
    changes.sort_by_key(|c| (c.0, c.1));
    for (start, end, new) in changes {
        if start < last {
            return Err("two differences are inside of each other".into());
        }
        code += &source[last..start];
        code += &new;
        last = end;
    }
    code += &source[last..to];
    while let Some((_, rest)) = code.split_once('\n').filter(|(line, _)| line.trim().is_empty()) {
        code = rest.to_owned();
    }
    if inside != deep && long_strings(base) {
        return Err("a text over several lines would move".into());
    }
    let mut lines = shift(&code, &inside, &deep);
    if !outputs.is_empty() {
        let list = outputs.iter().map(|n| variable(lang, n)).collect::<Vec<_>>().join(", ");
        let list = if outputs.len() > 1 { facts.tuple.map_or("{}", |t| t.0).replace("{}", &list) } else { list };
        // Without it, each of them has the type of any of them.
        let list = if outputs.len() > 1 && lang == Lang::TypeScript { format!("{list} as const") } else { list };
        let word = if matches!(lang, Lang::Ruby | Lang::Rust) { "" } else { "return " };
        let end = if lang == Lang::Rust { "" } else { ending(text, facts.end) };
        lines += &format!("\n{deep}{word}{list}{end}");
    }
    let shape = match (method, object || me.is_none() && lang == Lang::Ruby) {
        (false, _) => facts.function,
        (true, true) => facts.method,
        (true, false) if rspec(text, host) => facts.method,
        (true, false) => facts.static_method,
    };
    let shape = if lang == Lang::Go { if object { facts.method } else { facts.function } } else { shape };
    let holder = me.clone().filter(|_| object);
    if let (Some(me), Lang::Python) = (&holder, lang) { params.insert(0, me.clone()); }
    if lang == Lang::Rust && object {
        let p = tree.with_role(inner[0][inner[0].len() - 1], Role::Param).next();
        params.insert(0, p.map_or("&self".into(), |p| slice(text, p).to_owned()));
    }
    let receiver_text = tree.with_role(owner, Role::Param).next().map_or("", |p| slice(text, p));
    let result = match (&result, facts.typed && lang != Lang::TypeScript) {
        (Some(t), _) if matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp) => t.clone(),
        (Some(t), _) if t.starts_with(':') => t.clone(),
        (Some(t), _) => facts.result.replace("{type}", t),
        (None, true) if lang == Lang::CSharp && asynchronous => "Task".into(),
        (None, true) if matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp) => "void".into(),
        _ => String::new(),
    };
    let head = shape
        .replace("{async}", if asynchronous { "async " } else { "" })
        .replace("{name}", &name)
        .replace("{receiver}", receiver_text)
        .replace("{params}", &params.join(", "))
        .replace("{result}", &result)
        .replace("{indent}", &outer);
    let head = match lang {
        Lang::Ruby => head.replace("()", ""),
        Lang::JavaScript | Lang::TypeScript if across => format!("export {head}"),
        Lang::Rust if across => format!("pub(crate) {head}"),
        _ => head,
    };
    let head = if facts.close == "}" && tree.child(owner, Role::Body).is_some_and(|b| source[tree.node(b).start as usize..].starts_with('{')) {
        let body = tree.child(owner, Role::Body).map_or(0, |b| tree.node(b).start as usize);
        let own_line = source[line_start(source, body)..body].trim().is_empty();
        let open = if own_line { format!("\n{outer}{{") } else { " {".into() };
        format!("{}{open}", head.trim_end_matches('{').trim_end())
    } else {
        head
    };
    let close = if facts.close.is_empty() { String::new() } else { format!("{outer}{}\n", facts.close) };
    let gap = if outer.is_empty() { facts.gap } else { "\n" };
    let helper = format!("{outer}{head}\n{lines}\n{close}{gap}");
    let mut edits = vec![Edit { path: text.path.clone(), start: at, end: at, text: helper }];
    edits.extend(project.missing(text, &format!("{} {result}", params.join(", "))));
    let mut told: HashSet<&str> = HashSet::new();
    for r in runs.iter().filter(|r| away(r)) {
        if told.insert(&r.text.path) {
            edits.extend(import::helper(project, text, r.text, &name)?);
        }
    }
    for (i, r) in runs.iter().enumerate() {
        let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        let mut args: Vec<String> = inputs.iter().zip(&lent).map(|(n, how)| format!("{how}{}", variable(lang, &own(n)))).collect();
        args.extend(holes.iter().map(|h| h.values[i].clone()));
        let their = receiver(r.text, inner[i][inner[i].len() - 1], class.is_some());
        let callee = match (method, object) {
            _ if lang == Lang::Go => their.filter(|_| object).map_or(name.clone(), |t| format!("{t}.{name}")),
            (false, _) => name.clone(),
            (true, true) if lang == Lang::Python => format!("{}.{name}", their.unwrap_or("self".into())),
            (true, true) => format!("{}{name}", facts.this),
            (true, false) if matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) => {
                format!("{}.{name}", class.map_or("", |c| tree.name(c)))
            }
            (true, false) => format!("{}{name}", facts.class),
        };
        let call = format!("{callee}({})", args.join(", "));
        let call = if lang == Lang::Ruby && args.is_empty() { callee } else { call };
        let call = match (asynchronous, lang) {
            (false, _) => call,
            (true, Lang::Rust) => format!("{call}.await"),
            (true, _) => format!("await {call}"),
        };
        let end = ending(r.text, facts.end);
        let line = if returns && !matches!(lang, Lang::Ruby | Lang::Rust) {
            format!("return {call}{end}")
        } else if returns {
            call
        } else if wanted[i].is_empty() {
            format!("{call}{end}")
        } else {
            let theirs: Vec<String> = outputs.iter().map(own).collect();
            // Go and TypeScript may not compile with a variable nobody reads.
            let idle = |k: usize| (lang == Lang::Go || script && outputs.len() > 1) && !wanted[i].contains(&outputs[k]);
            let nobody = if script { "" } else { "_" };
            let bound = |n: &String| if lang == Lang::Rust && touched_after(r, inner[i][0], n) && changeable(r.text, &r.nodes, n) { format!("mut {n}") } else { variable(lang, n) };
            let list = theirs.iter().enumerate().map(|(k, n)| if idle(k) { nobody.into() } else { bound(n) }).collect::<Vec<_>>().join(", ");
            let list = list.trim_end_matches([',', ' ']).to_owned();
            let theirs: Vec<String> = theirs.into_iter().enumerate().filter(|(k, _)| !idle(*k)).map(|(_, n)| n).collect();
            let list = if outputs.len() > 1 { facts.tuple.map_or("{}", |t| t.1).replace("{}", &list) } else { list };
            let fresh = theirs.iter().filter(|n| fresh(r, n)).count();
            let bind = if fresh == theirs.len() {
                facts.bind.0
            } else if fresh == 0 || lang == Lang::Go {
                if fresh > 0 { facts.bind.0 } else { facts.bind.1 }
            } else {
                return Err("it declares some of what it gives, not all".into());
            };
            let again = script && theirs.iter().any(|n| assigned_after(r, inner[i][0], n));
            let bind = if again { bind.replace("const ", "let ") } else { bind.to_owned() };
            let ty = project.type_of(r.text, &inner[i], &theirs[0]).unwrap_or_default();
            format!("{}{call}{end}", bind.replace("{type}", &ty).replace("{}", &list))
        };
        let (start, stop) = r.span();
        edits.push(Edit { path: r.text.path.clone(), start, end: stop, text: line });
    }
    let how = format!("{name} holds what {} places repeat", runs.len());
    Ok(Extracted { edits, how, name })
}

/// The class whose body this block is.
fn class_of(text: &Text, block: NodeId) -> Option<NodeId> {
    let up = text.parents[block as usize];
    (up != NONE && text.tree.node(up).kind == Kind::Class && text.tree.node(block).role == Role::Body).then_some(up)
}

/// The block of a `describe`, where Ruby's specs define what they share.
fn rspec(text: &Text, block: NodeId) -> bool {
    let tree = &text.tree;
    let f = text.parents[block as usize];
    if tree.lang != Lang::Ruby || f == NONE || tree.node(f).kind != Kind::Function {
        return false;
    }
    let call = text.parents[f as usize];
    call != NONE && tree.node(call).kind == Kind::Call
        && tree.child(call, Role::Callee).is_some_and(|c| matches!(tree.name(c), "describe" | "context"))
}

/// Blocks of tests run on the object that has the methods around them.
fn own_object(text: &Text, f: NodeId) -> bool {
    let tree = &text.tree;
    if !tree.node(f).is(flag::LAMBDA) {
        return true;
    }
    let call = text.parents[f as usize];
    let name = tree.child(call, Role::Callee).map_or("", |c| tree.name(c));
    matches!(name, "it" | "specify" | "example" | "scenario" | "before" | "after" | "around" | "test" | "should" | "setup" | "teardown")
}

fn variable(lang: Lang, name: &str) -> String {
    if lang == Lang::Php { format!("${name}") } else { name.to_owned() }
}

/// C++: a number, a pointer or a reference.
fn plain(ty: &str) -> bool {
    ty.ends_with(['*', '&']) || words(ty).all(|w| {
        matches!(w, "const" | "std" | "bool" | "char" | "int" | "unsigned" | "signed" | "long" | "short" | "float" | "double" | "size_t" | "string_view")
            || w.ends_with("_t") && w.contains("int")
    })
}

fn simple(ty: &str) -> bool {
    matches!(ty, "bool" | "char" | "usize" | "isize" | "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64" | "f32" | "f64")
}

/// The parameter that holds the object of a method.
fn receiver(text: &Text, function: NodeId, class: bool) -> Option<String> {
    let tree = &text.tree;
    let carried = match tree.lang {
        Lang::Python => class && !tree.with_role(function, Role::Decorator).any(|d| tree.name(d) == "staticmethod"),
        Lang::Go | Lang::Rust => tree.node(function).is(flag::METHOD),
        _ => false,
    };
    carried.then(|| tree.with_role(function, Role::Param).next().map(|p| tree.name(p).to_owned())).flatten()
}

/// Not in a function that the run itself declares.
fn outside_function(r: &Run, id: NodeId) -> bool {
    let mut at = id;
    while at != NONE && r.text.tree.node(at).kind != Kind::Function {
        if r.nodes.contains(&at) {
            return true;
        }
        at = r.text.parents[at as usize];
    }
    false
}

fn has_return(r: &Run) -> bool {
    r.all().any(|n| r.text.tree.node(n).kind == Kind::Return && outside_function(r, n) )
}

/// Words before the run, or before a block around it, that change what it means.
fn surroundings(r: &Run, host: NodeId) -> Result<(), String> {
    let (tree, source) = (&r.text.tree, &r.text.source);
    if !matches!(tree.lang, Lang::Rust | Lang::CSharp) {
        return Ok(());
    }
    for id in r.around().into_iter().filter(|n| *n > host).chain([r.nodes[0]]) {
        // `bench!(name(sizes) { … })`: the macro says what the names in it are.
        if tree.node(id).kind == Kind::Call && tree.node(id).is(flag::MACRO) {
            return Err("it is written for a macro".into());
        }
        let start = tree.node(id).start as usize;
        let before = source[..start].trim_end();
        let marks = ["unsafe", "checked", "unchecked"];
        if marks.iter().any(|m| before.ends_with(m) || source[start..].starts_with(m) && id != r.nodes[0]) || before.ends_with(']') && before[line_start(before, before.len())..].trim_start().starts_with(['#', '[']) && id == r.nodes[0] {
            return Err("what is written before it changes what it means".into());
        }
        if tree.node(id).kind == Kind::Function {
            let body = tree.child(id, Role::Body).map_or(start, |b| tree.node(b).start as usize);
            if words(&source[start..body.max(start)]).any(|w| w == "unsafe") {
                return Err("what is written before it changes what it means".into());
            }
        }
    }
    Ok(())
}

/// What the macros of C do without saying it where they are used: return,
/// jump, or read a variable of the function.
fn macros(project: &Project, r: &Run) -> Result<(), String> {
    let tree = &r.text.tree;
    let known = bindings(r);
    // Moved with its `return`, a whole function returns as before.
    let returns = r.whole && has_return(r);
    let mut done: HashSet<String> = HashSet::new();
    let own: HashSet<&str> = r.text.source.match_indices("define ").filter_map(|(i, d)| words(&r.text.source[i + d.len()..]).next()).collect();
    for id in r.all() {
        let name = tree.name(id);
        if !matches!(tree.node(id).kind, Kind::Name | Kind::Type) || !shouted(name) && !own.contains(name) {
            continue;
        }
        let said: HashSet<&str> = words(slice(r.text, r.text.parents[id as usize])).collect();
        for body in defined(project, name) {
            for w in words(&body) {
                if !returns && LEAVES.contains(&w) {
                    return Err(format!("the macro {name} may leave the function"));
                }
                if known.contains(w) && !said.contains(w) && !body.starts_with(&format!("({w}")) {
                    return Err(format!("the macro {name} reads `{w}`"));
                }
            }
            // C++ writes its tests with macros that return nothing.
            if tree.lang == Lang::C && !returns && inner_leaves(project, &body, &mut done) {
                return Err(format!("the macro {name} may leave the function"));
            }
        }
    }
    Ok(())
}

/// What depends on the function it is written in.
const CALLERS: [&str; 17] = [
    "_getframe", "currentframe", "stack", "locals", "caller", "caller_locations", "binding", "__method__", "debug_backtrace", "func_get_args",
    "get_defined_vars", "compact", "getCallingMethodName", "__func__", "__FUNCTION__", "Caller", "__LINE__",
];
const LEAVES: [&str; 4] = ["return", "goto", "break", "continue"];

fn shouted(name: &str) -> bool {
    name.len() > 2 && name.chars().all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_')
}

/// What the macros of this name are replaced by.
fn defined(project: &Project, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for path in project.holding(name) {
        let text = project.text(path);
        let Some(text) = text.as_ref() else { continue };
        for (at, _) in text.source.match_indices(&format!("define {name}")) {
            let rest = &text.source[at + 7 + name.len()..];
            if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let lines = rest.split_inclusive('\n').scan(true, |on, l| on.then(|| { *on = l.trim_end().ends_with('\\'); l }));
            out.push(lines.collect());
        }
    }
    out
}

/// Every word of a macro and of those it is made of.
fn spread(project: &Project, name: &str, into: &mut HashSet<String>) {
    for body in defined(project, name) {
        for w in words(&body) {
            if into.insert(w.to_owned()) && shouted(w) {
                spread(project, w, into);
            }
        }
    }
}

/// Is the parameter `k` of the macro a part of a word: `L##text`?
fn pasted(project: &Project, name: &str, k: usize, depth: u32) -> bool {
    depth > 0 && defined(project, name).iter().any(|def| {
        let Some((params, body)) = def.strip_prefix('(').and_then(|d| d.split_once(')')) else { return false };
        let Some(own) = params.split(',').nth(k).map(str::trim) else { return false };
        let flat: String = body.split_whitespace().collect::<Vec<_>>().join(" ").replace(" ##", "##").replace("## ", "##");
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        flat.match_indices(own).any(|(i, _)| {
            let (before, after) = (&flat[..i], &flat[i + own.len()..]);
            if word(before.chars().next_back()) || word(after.chars().next()) {
                return false;
            }
            // `PUGIXML_TEXT(text)`: the same question to the other macro.
            let call = before.rfind('(').map(|open| (words(&before[..open]).last().unwrap_or(""), before[open..].matches(',').count()));
            before.ends_with("##") || after.starts_with("##") || call.is_some_and(|(next, j)| next != name && pasted(project, next, j, depth - 1))
        })
    })
}

/// `"a" NAME "b"` is one text.
fn beside_text(text: &Text, place: NodeId) -> bool {
    let n = text.tree.node(place);
    let before = text.source[..n.start as usize].trim_end().chars().next_back();
    let after = text.source[n.end as usize..].trim_start().chars().next();
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '"');
    part(after) || part(before) && !text.source[..n.start as usize].trim_end().ends_with("return")
}

/// `ASSERT_TRUE` is `ASSERT_TRUE_MESSAGE`, that is `FAIL`, that returns.
fn inner_leaves(project: &Project, body: &str, done: &mut HashSet<String>) -> bool {
    words(body).filter(|w| shouted(w)).any(|w| {
        done.insert(w.to_owned())
            && defined(project, w).iter().any(|b| words(b).any(|w| w == "return" || w == "goto") || inner_leaves(project, b, done))
    })
}

/// Jumps and marks that only mean something where they are.
fn leaves(r: &Run) -> Result<(), String> {
    let tree = &r.text.tree;
    // Vitest and Jest write the text back where the call is: one place each.
    if r.all().any(|n| tree.node(n).kind == Kind::Call && tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).contains("InlineSnapshot"))) {
        return Err("a snapshot is written where it is called".into());
    }
    for id in r.all() {
        let n = tree.node(id);
        let own = outside_function(r, id);
        match n.kind {
            Kind::Yield | Kind::YieldFrom if own => return Err("it yields".into()),
            Kind::Goto | Kind::Label => return Err("it jumps".into()),
            Kind::Defer if !r.whole => return Err("it leaves work for the end of the function".into()),
            Kind::ScopeDecl => return Err("it declares names of another scope".into()),
            Kind::Break | Kind::Continue if own => {
                let mut at = r.text.parents[id as usize];
                while !r.nodes.contains(&at) && !matches!(tree.node(at).kind, Kind::Loop | Kind::Switch) {
                    at = r.text.parents[at as usize];
                }
                let inside = matches!(tree.node(at).kind, Kind::Loop | Kind::Switch);
                if !inside || !r.all().any(|k| k == at) {
                    return Err("it leaves the loop around it".into());
                }
            }
            Kind::Unary if n.op == Op::Try && !r.whole && tree.lang == Lang::Rust => return Err("it returns from the function around it".into()),
            Kind::Function | Kind::Class if r.nodes.contains(&id) => return Err("it declares functions".into()),
            Kind::Unread => return Err("a part of it cannot be read".into()),
            _ => {}
        }
    }
    Ok(())
}

/// Variables a run needs from around it, those it leaves for what follows, and
/// those it sets while they are declared outside of it.
fn flow(r: &Run, functions: &[NodeId]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let tree = &r.text.tree;
    let (from, to) = r.range();
    let outer = functions[functions.len() - 1];
    let whole = tree.subtree(outer);
    let scopes = Scopes::of(r.text, outer);
    let mut looped = false;
    let mut at = r.text.parents[r.nodes[0] as usize];
    while at != NONE && at != functions[0] {
        looped |= tree.node(at).kind == Kind::Loop;
        at = r.text.parents[at as usize];
    }
    // The outermost loop, or function that others call, around the run.
    let turns = r.around().into_iter().rfind(|n| *n > outer && matches!(tree.node(*n).kind, Kind::Loop | Kind::Function));
    let writes = |id: NodeId| {
        let mut at = id;
        // `(a, b) = …`, not `a.b = …`.
        while matches!(tree.node(r.text.parents[at as usize]).kind, Kind::Tuple | Kind::List | Kind::Spread | Kind::Map | Kind::Entry | Kind::Composite) && tree.node(at).role != Role::Target {
            at = r.text.parents[at as usize];
        }
        // `({ open, close }) => …`: a parameter gives them.
        let given = || matches!(tree.node(r.text.parents[at as usize]).kind, Kind::Param | Kind::Case);
        tree.node(at).role == Role::Target || tree.node(at).role == Role::Pattern && given()
    };
    // Every place a variable is named: who holds it, where, and is it written there.
    let mut seen: Vec<(NodeId, NodeId, bool)> = Vec::new();
    for id in whole.clone() {
        let n = tree.node(id);
        let named = n.kind == Kind::Name || n.kind == Kind::Function && id != outer && n.sym != NONE || n.kind == Kind::Param && n.sym != NONE;
        if named {
            if let Some(holder) = scopes.holder(if n.kind == Kind::Function { r.text.parents[id as usize] } else { id }).filter(|_| n.kind != Kind::Function) {
                seen.push((holder, id, writes(id) || n.kind == Kind::Param));
            } else if n.kind == Kind::Function {
                seen.push((scopes.around(id), id, true));
            }
        }
    }
    let (mut needs, mut gives, mut bare) = (Vec::new(), Vec::new(), Vec::new());
    // Python, Ruby and PHP declare nothing.
    let declares = !matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php);
    // There nothing can be read before it is set.
    let strict = matches!(tree.lang, Lang::CSharp | Lang::Rust);
    // In C a number: an object may be filled through its address.
    let number = |up: NodeId| {
        let held = |id: NodeId| tree.node(id).op == Op::Ref && tree.child(id, Role::Value).is_some_and(|v| tree.with_role(up, Role::Target).any(|t| tree.name(t) == tree.name(v)));
        matches!(tree.lang, Lang::C | Lang::Cpp) && tree.child(up, Role::Type).is_some_and(|t| !tree.name(t).contains(['*', '&']) && plain(tree.name(t))) && !whole.clone().any(held)
    };
    let declared = |id: NodeId| {
        let up = r.text.parents[id as usize];
        tree.node(up).kind == Kind::Let && tree.node(id).role == Role::Target
    };
    let empty = |id: NodeId| declared(id) && tree.child(r.text.parents[id as usize], Role::Value).is_none() && (strict || number(r.text.parents[id as usize]));
    let mut done: HashSet<(NodeId, &str)> = HashSet::new();
    for &(holder, first, _) in seen.iter().filter(|s| (from..to).contains(&s.1)) {
        let name = tree.name(first);
        if name == "_" {
            continue;
        }
        // Declared by a block of the run: nobody else sees it.
        if (from..to).contains(&holder) || !done.insert((holder, name)) {
            continue;
        }
        let own = |s: &&(NodeId, NodeId, bool)| s.0 == holder && tree.name(s.1) == name;
        let before = seen.iter().filter(own).any(|s| s.2 && s.1 < from && !empty(s.1));
        let after = seen.iter().filter(own).any(|s| s.2 && s.1 >= to);
        // Set by a statement of the run before anything reads it.
        let set = {
            let up = r.text.parents[first as usize];
            let assigns = matches!(tree.node(up).kind, Kind::Let | Kind::Assign) && r.nodes.contains(&up) && tree.node(up).op == Op::None;
            assigns && tree.node(first).role == Role::Target
                && !tree.with_role(up, Role::Value).any(|v| tree.subtree(v).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name))
        };
        let around = before || looped && after;
        if around && !set {
            needs.push((first, name.to_owned()));
        }
        let written = seen.iter().filter(own).any(|s| s.2 && (from..to).contains(&s.1));
        // The next turn starts from what this one leaves.
        let carried = around && !set && turns.is_some_and(|t| seen.iter().filter(own).any(|s| s.2 && s.1 < t));
        let read = seen.iter().filter(own).any(|s| s.1 >= to || looped && around && s.1 < from && !s.2 || carried && !s.2 && s.1 >= from);
        if written && read {
            gives.push((first, name.to_owned()));
        }
        let outside = seen.iter().filter(own).any(|s| declared(s.1) && s.1 < from) && !seen.iter().filter(own).any(|s| declared(s.1) && (from..to).contains(&s.1));
        if declares && written && outside && !(around && !set) {
            bare.push((first, name.to_owned()));
        }
    }
    let list = |v: Vec<(NodeId, String)>| v.into_iter().map(|p| p.1).collect();
    (list(needs), list(gives), list(bare))
}

/// Is the variable declared by the run?
fn fresh(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.nodes.iter().copied().any(|id| {
        tree.node(id).kind == Kind::Let
            && tree.with_role(id, Role::Target).any(|t| names(r.text, t).iter().any(|n| tree.name(*n) == name))
    })
}

fn assigned_after(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let last = r.nodes[r.nodes.len() - 1];
    (last + tree.node(last).size..function + tree.node(function).size).any(|id| {
        tree.node(id).kind == Kind::Assign && tree.with_role(id, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name)
    })
}

/// Rust: what may change it after the run: `x = …`, `&mut x`, `x.push(…)`.
fn touched_after(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let (_, to) = r.range();
    (to..function + tree.node(function).size).filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).any(|id| {
        let above = tree.node(r.text.parents[id as usize]);
        tree.node(id).role == Role::Target || above.op == Op::RefMut
            || above.kind == Kind::Member && above.role == Role::Callee && !matches!(tree.name(r.text.parents[id as usize]), "len" | "is_empty" | "iter" | "get" | "contains" | "clone" | "as_ref" | "as_str" | "unwrap" | "contains_key")
    })
}

/// Rust: every use of the variable is through its methods, its fields, a
/// reference or a macro: a reference does as well.
fn only_seen(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).all(|id| {
        let above = tree.node(r.text.parents[id as usize]);
        tree.node(id).role == Role::Object && above.kind == Kind::Member
            || above.kind == Kind::Unary && above.op == Op::Ref
            || above.kind == Kind::Call && above.is(flag::MACRO) && tree.node(id).role == Role::Arg
    })
}

/// Rust: `let mut x`, `mut x: T`.
fn changeable(text: &Text, functions: &[NodeId], name: &str) -> bool {
    let tree = &text.tree;
    functions.iter().flat_map(|f| tree.subtree(*f)).any(|id| {
        let n = tree.node(id);
        let own = n.kind == Kind::Param && tree.name(id) == name
            || n.kind == Kind::Let && tree.child(id, Role::Target).is_some_and(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name);
        own && slice(text, id).trim_start_matches("let ").starts_with("mut ")
    })
}

/// A struct given by value while a pointer to it is somewhere: what is written
/// through the pointer does not reach the copy.
fn pointed(text: &Text, function: NodeId, name: &str, ty: &str) -> bool {
    const HELD: [&str; 6] = ["bytes.Buffer", "strings.Builder", "sync.Mutex", "sync.RWMutex", "sync.WaitGroup", "sync.Once"];
    let tree = &text.tree;
    let own = !ty.contains('*') && !["[]", "map[", "chan ", "func("].iter().any(|s| ty.starts_with(s)) && ty.contains(|c: char| c.is_uppercase() || c == '.' || c == '_');
    HELD.contains(&ty) || own && tree.subtree(function).any(|id| {
        matches!(tree.node(id).op, Op::Ref | Op::RefMut)
            && tree.child(id, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Name && tree.name(v) == name)
    })
}

/// Does a function written there hold the variable, and one of the two sides
/// change it? The run would work on a copy, or give one.
fn meanwhile(r: &Run, functions: &[NodeId], name: &str) -> bool {
    let tree = &r.text.tree;
    let (from, to) = r.range();
    // For the run, then for what is around it: held by a function, changed outside of one.
    let (mut held, mut changed) = ([false; 2], [false; 2]);
    for id in tree.subtree(functions[functions.len() - 1]).filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name) {
        let side = usize::from(!(from..to).contains(&id));
        let writes = tree.node(id).role == Role::Target && tree.node(r.text.parents[id as usize]).kind != Kind::Let;
        let mut at = r.text.parents[id as usize];
        while at != NONE && tree.node(at).kind != Kind::Function {
            at = r.text.parents[at as usize];
        }
        if functions.contains(&at) {
            changed[side] |= writes;
        } else if writes {
            return true;
        } else {
            held[side] = true;
        }
    }
    held[0] && changed[1] || held[1] && changed[0]
}

/// Does it write inside of the variable?
fn changed(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().any(|id| {
        tree.node(id).role == Role::Target && matches!(tree.node(id).kind, Kind::Member | Kind::Index)
            && tree.subtree(id).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name)
    })
}

/// Variables of Go that are written and never read: it would not compile.
pub fn unread(text: &Text) -> HashSet<(String, String)> {
    let tree = &text.tree;
    let mut out = HashSet::new();
    for f in tree.functions().filter(|f| text.parents[*f as usize] == 0) {
        let scopes = Scopes::of(text, f);
        let (mut all, mut read) = (HashSet::new(), HashSet::new());
        for id in tree.subtree(f).filter(|n| tree.node(*n).kind == Kind::Name) {
            let Some(holder) = scopes.holder(id).filter(|_| tree.name(id) != "_") else { continue };
            let written = tree.node(id).role == Role::Target && matches!(tree.node(text.parents[id as usize]).kind, Kind::Let | Kind::Assign);
            if written { &mut all } else { &mut read }.insert((holder, tree.name(id)));
        }
        out.extend(all.difference(&read).map(|v| (tree.name(f).to_owned(), v.1.to_owned())));
    }
    out
}

/// What of PHP writes in the variable it is given.
const FILLS: [&str; 24] = [
    "array_shift", "array_unshift", "array_pop", "array_push", "array_splice", "array_walk", "sort", "rsort", "usort", "uasort", "uksort",
    "ksort", "krsort", "asort", "arsort", "natsort", "shuffle", "next", "prev", "reset", "end", "preg_match", "preg_match_all", "settype",
];

/// Does it write in an array that is read after it, and that it does not give?
fn filled(r: &Run, function: NodeId, gives: &[String]) -> bool {
    let tree = &r.text.tree;
    let (_, to) = r.range();
    let after: HashSet<&str> = (to..function + tree.node(function).size).filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n)).collect();
    r.all().any(|id| {
        let n = tree.node(id);
        let filled = n.kind == Kind::Index && n.role == Role::Target
            || n.kind == Kind::Call && tree.child(id, Role::Callee).is_some_and(|c| FILLS.contains(&tree.name(c)));
        filled && tree.subtree(id).any(|n| {
            tree.node(n).kind == Kind::Name && after.contains(tree.name(n)) && !gives.iter().any(|g| g == tree.name(n))
        })
    })
}

/// What the body of this function is indented by.
fn step(text: &Text, function: NodeId) -> Option<String> {
    let tree = &text.tree;
    let first = tree.node(tree.children(tree.child(function, Role::Body)?).next()?).start as usize;
    let head = tree.node(function).start as usize;
    if line_start(&text.source, first) <= head {
        return None;
    }
    let more = indent(&text.source, first).strip_prefix(indent(&text.source, head))?;
    (!more.is_empty()).then(|| more.to_owned())
}

/// What the file indents by.
fn unit(source: &str) -> String {
    if source.lines().any(|l| l.starts_with('\t')) && !source.lines().any(|l| l.starts_with("    ") || l.starts_with("  ")) {
        return "\t".into();
    }
    let tabs = source.lines().filter(|l| l.starts_with('\t')).count();
    let spaces = source.lines().filter(|l| l.starts_with("  ")).count();
    if tabs > spaces {
        return "\t".into();
    }
    let least = source.lines().map(|l| l.len() - l.trim_start_matches(' ').len()).filter(|n| *n > 1).min();
    " ".repeat(least.unwrap_or(4).min(8))
}

/// The same lines at another depth.
pub fn shift(code: &str, from: &str, to: &str) -> String {
    if from == to {
        return code.to_owned();
    }
    code.split('\n')
        .map(|l| match l.strip_prefix(from) {
            _ if l.trim().is_empty() => String::new(),
            Some(rest) => format!("{to}{rest}"),
            None => l.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A string over several lines would change if its lines moved.
fn long_strings(r: &Run) -> bool {
    r.all().any(|n| {
        matches!(r.text.tree.node(n).kind, Kind::Literal | Kind::Template) && slice(r.text, n).contains('\n')
    })
}

/// A name for what several places do: what it gives, or the words their names
/// share, or what the test around them is about.
fn helper(project: &Project, runs: &[Run], title: &str, gives: &[String], host: NodeId) -> String {
    let (text, tree) = (runs[0].text, &runs[0].text.tree);
    let lang = tree.lang;
    let checks = runs[0].all().any(|n| {
        tree.node(n).kind == Kind::Assert || tree.node(n).kind == Kind::Call
            && tree.child(n, Role::Callee).is_some_and(|c| {
                let name = tree.name(c).to_lowercase();
                name.starts_with("assert") || name.starts_with("expect") || matches!(name.as_str(), "fatal" | "fatalf" | "errorf" | "error")
            })
    });
    let mut title = title.trim_matches('_').to_owned();
    for start in ["test_", "it_"] {
        title = title.strip_prefix(start).map_or(title.clone(), str::to_owned);
    }
    if title.is_empty() || title == "test" {
        title = described(text, host).unwrap_or_else(|| "steps".into());
    }
    let base = match (gives, checks) {
        ([only], _) => format!("make_{}", only.trim_matches('_')),
        (_, true) => format!("check_{title}"),
        _ if sci_dup::is_test(&text.path) => format!("prepare_{title}"),
        _ => format!("shared_{title}"),
    };
    let known: HashSet<&str> = runs.iter().flat_map(|r| words(&r.text.source)).collect();
    let base = styled(&base, text);
    let base = match lang {
        Lang::CSharp => base[..1].to_uppercase() + &base[1..],
        Lang::Python => format!("_{base}"),
        _ => base,
    };
    let more = if base.contains('_') { "_" } else { "" };
    std::iter::once(base.clone()).chain((2..).map(|i| format!("{base}{more}{i}"))).find(|n| !known.contains(n.as_str()) && project.vacant(text, n)).unwrap_or(base)
}

/// `describe('the parser', () => …)`: the first words of the text.
fn described(text: &Text, host: NodeId) -> Option<String> {
    let tree = &text.tree;
    let mut at = host;
    while at != NONE {
        if tree.node(at).kind == Kind::Call {
            let said = tree.child(at, Role::Arg).filter(|a| tree.node(*a).op == Op::Str)?;
            let list: Vec<String> = tree.name(said).split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| w.len() > 1 && !matches!(*w, "the" | "should" | "when" | "and" | "with" | "for"))
                .take(3).map(str::to_lowercase).collect();
            let fine = !list.is_empty() && !list[0].starts_with(|c: char| c.is_numeric());
            return fine.then(|| list.join("_"));
        }
        at = text.parents[at as usize];
    }
    None
}

/// The words two names have in common, or the first of them.
pub fn title(names: &[&str]) -> String {
    let names: Vec<&str> = names.iter().copied().filter(|n| !n.is_empty()).collect();
    if names.is_empty() {
        return String::new();
    }
    let all: Vec<Vec<String>> = names.iter().map(|n| parts(n)).collect();
    let shared: Vec<String> = all[0].iter().filter(|w| all.iter().all(|a| a.contains(w))).cloned().collect();
    let words = if shared.iter().any(|w| w != "test") { shared } else { all[0].clone() };
    words.into_iter().take(5).collect::<Vec<_>>().join("_")
}

/// `maxSize`, `MAX_SIZE`: max, size.
pub fn parts(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut lower = false;
    for c in s.chars() {
        if !c.is_alphanumeric() || c.is_uppercase() && lower {
            out.push(String::new());
        }
        if c.is_alphanumeric() {
            out.last_mut().unwrap().extend(c.to_lowercase());
        }
        lower = c.is_lowercase();
    }
    out.retain(|w| !w.is_empty());
    out
}
