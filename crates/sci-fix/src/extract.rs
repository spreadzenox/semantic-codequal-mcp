//! The same statements in several places become one function, called there.
use crate::align::{align, Side};
use crate::call::{above, ending, same_meanings};
use crate::holes::{styled, Values, MOST};
use crate::lang::{facts, Facts};
use crate::name::About;
use crate::exits::{self, Sure};
use crate::{dress, gather, hints, import, layout, moved, own, place};
use crate::project::{free, words, Project};
use crate::scopes::Scopes;
use crate::swift;
use crate::view::{bound, indent, line_end, line_start, names, slice, Func, Held};
use crate::Edit;
use sci_engine::pair::Text;
use crate::outside::{self, Seen};
use sci_uast::{cut, flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Consecutive statements of one block.
#[derive(Clone)]
pub struct Run<'a> {
    pub text: &'a Text,
    pub nodes: Vec<NodeId>,
    /// They are all of a function.
    pub whole: bool,
    /// What the functions around it bind, worked out once for all that is cut from it.
    pub(crate) names: Rc<OnceCell<Rc<HashSet<String>>>>,
}

/// Most values a helper receives, and gives.
const INPUTS: usize = 5;
const OUTPUTS: usize = 2;
/// Types asked of who gives the name: with more, writing it by hand is as short.
const ASKED: usize = 3;
/// How a type that the code does not say starts in the diff.
pub const UNKNOWN: &str = "TYPE_";
/// TypeScript: `a?: T` may be given nothing.
const MAYBE: &str = " | undefined";
/// Lines of a statement that is worth a function by itself.
const ALONE: usize = 3;

impl<'a> Run<'a> {
    /// The statements written on these lines.
    pub fn at_lines(text: &'a Text, lines: (u32, u32)) -> Option<Self> {
        // At the top of a file they belong to no function.
        let nodes = text.statements(lines)?;
        let in_function = text.tree.node(text.parents[nodes[0] as usize]).kind == Kind::Block;
        let run = Self { whole: false, text, nodes, names: Rc::default() };
        (in_function && (run.nodes.len() > 1 || run.lines() > ALONE)).then_some(run)
    }

    pub fn of(f: &Func<'a>) -> Self {
        let tree = &f.text.tree;
        let doc = |n: NodeId| tree.node(n).kind == Kind::Literal && tree.node(n).op == Op::Str;
        let nodes = tree.children(f.body).filter(|n| tree.lang != Lang::Python || !doc(*n)).collect();
        Self { whole: true, text: f.text, nodes, names: Rc::default() }
    }

    /// `fun day(s) = parse(s)`, `s => parse(s)`: the function is made of this one value.
    /// Is it all that its function does, so that nothing but a call would be left there?
    pub(crate) fn alone(&self) -> bool {
        let tree = &self.text.tree;
        let block = self.text.parents[self.nodes[0] as usize];
        self.whole || block != NONE && self.text.parents[block as usize] != NONE && tree.node(self.text.parents[block as usize]).kind == Kind::Function
            && !self.text.name(self.text.parents[block as usize]).is_empty() && tree.children(block).count() == self.nodes.len()
    }

    pub(crate) fn bodied(&self) -> bool {
        let tree = &self.text.tree;
        let block = self.text.parents[self.nodes[0] as usize];
        let at = |n: NodeId| &self.text.source[tree.node(n).start as usize..];
        self.nodes.len() == 1 && matches!(tree.lang, Lang::Kotlin | Lang::CSharp | Lang::JavaScript | Lang::TypeScript | Lang::Php)
            && block != NONE && tree.node(block).kind == Kind::Block && self.text.parents[block as usize] != NONE
            && tree.node(self.text.parents[block as usize]).kind == Kind::Function && !at(block).starts_with('{') && !at(self.nodes[0]).starts_with("return")
    }

    pub fn span(&self) -> (usize, usize) {
        let tree = &self.text.tree;
        let source = &self.text.source;
        let start = tree.node(self.nodes[0]).start as usize;
        let end = tree.node(self.nodes[self.nodes.len() - 1]).end as usize;
        // What is before it on its line is the head of the function.
        if self.bodied() {
            return (start, end);
        }
        let line = line_start(source, start);
        // A statement before it on its line stays: only its own declaration prefix is ours.
        let start = if source[line..start].contains([';', '{', '}']) { start } else { line + (source[line..].len() - source[line..].trim_start().len()) };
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
        Self { nodes: self.nodes[from..from + n].to_vec(), whole: false, text: self.text, names: self.names.clone() }
    }

    /// Which statements could be elsewhere; `early`: also those that may leave the
    /// function around them, with nothing to say.
    fn moves(&self, early: bool) -> Vec<bool> {
        let tree = &self.text.tree;
        let body = self.functions().first().and_then(|f| tree.child(*f, Role::Body));
        let last = body.and_then(|b| tree.children(b).last());
        let sent = sent(self);
        (0..self.nodes.len())
            .map(|i| {
                let alone = self.cut(i, 1);
                let early = early && exits::exits(&alone).is_some();
                !sent && !grouped(self.text, self.nodes[i]) && stays(&alone, early).is_ok() && (early || !has_return(&alone) || last == Some(self.nodes[i]))
            })
            .collect()
    }

    pub(crate) fn range(&self) -> (NodeId, NodeId) {
        let last = self.nodes[self.nodes.len() - 1];
        (self.nodes[0], last + self.text.tree.node(last).size)
    }

    pub fn all(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().flat_map(|n| self.text.tree.subtree(*n))
    }

    /// Is it of the function around the run, not of one inside of it?
    pub fn outside_function(&self, id: NodeId) -> bool {
        let tree = &self.text.tree;
        // `x?.let { return it }` of Kotlin and `each { return x }` of Ruby leave the function around.
        let through = tree.node(id).kind == Kind::Return && (tree.lang == Lang::Ruby || tree.lang == Lang::Kotlin && tree.name(id) == "^");
        let mut at = id;
        while at != NONE && (tree.node(at).kind != Kind::Function || through && tree.node(at).is(flag::LAMBDA)) {
            if self.nodes.contains(&at) {
                return true;
            }
            at = self.text.parents[at as usize];
        }
        false
    }

    fn may_leave(&self) -> bool {
        self.all().any(|id| exits::leaves(self, id))
    }

    /// What is around it, nearest first.
    pub(crate) fn around(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut at = self.text.parents[self.nodes[0] as usize];
        while at != NONE {
            out.push(at);
            at = self.text.parents[at as usize];
        }
        out
    }

    pub(crate) fn functions(&self) -> Vec<NodeId> {
        self.around().into_iter().filter(|n| self.text.tree.node(*n).kind == Kind::Function).collect()
    }
}

/// Rust: the macro called here, when it may leave its function: `bail!`, `ensure!`, and those that nobody here knows.
fn may_leave(project: &Project, text: &Text, id: NodeId) -> Option<String> {
    let tree = &text.tree;
    if tree.node(id).kind != Kind::Call || !tree.node(id).is(flag::MACRO) {
        return None;
    }
    let name = tree.child(id, Role::Callee).map_or("", |c| tree.name(c)).trim_end_matches('!');
    // `json!({ "id": id? })`
    let asks = ["?)", "?,", "?;", "?.", "? }", "return "].iter().any(|w| slice(text, id).contains(w));
    let rules = format!("macro_rules! {}", name.rsplit(':').next().unwrap_or(name));
    let own = || project.holding("macro_rules").filter_map(|path| project.beside(path)).any(|source| {
        source.split_once(rules.as_str()).is_some_and(|(_, rest)| !words(rest.split("\n}").next().unwrap_or("")).any(|w| matches!(w, "return" | "bail" | "ensure")))
    });
    (asks || !STAYS.contains(&name.rsplit(':').next().unwrap_or(name)) && !own()).then(|| name.to_owned())
}

/// Macros of Rust that do not leave the function they are written in; they may panic, which is the same from another one.
const STAYS: &[&str] = &[
    "print", "println", "eprint", "eprintln", "format", "format_args", "write", "writeln", "vec", "dbg", "panic", "todo", "unimplemented", "unreachable",
    "assert", "assert_eq", "assert_ne", "debug_assert", "debug_assert_eq", "debug_assert_ne", "assert_matches", "matches", "concat", "stringify", "env",
    "option_env", "include_str", "include_bytes", "cfg", "line", "file", "column", "module_path", "trace", "debug", "info", "warn", "error", "log", "event", "span",
    "debug_span", "info_span", "json", "anyhow", "eyre", "format_err", "smallvec", "hashmap", "params", "named_params", "addr_of", "addr_of_mut",
];

/// Two functions that would only call a third.
pub const HOLLOW: &str = "each of them would only call the new one";

pub struct Extracted {
    pub edits: Vec<Edit>,
    pub how: String,
    pub name: String,
    /// The file the function is in.
    pub path: String,
    /// What a person should still decide.
    pub doubt: Option<String>,
    pub open: Option<crate::Open>,
    /// Values it receives.
    pub takes: usize,
    /// Each place gives it something that the others do not.
    pub differs: bool,
    pub asks: Asks,
    /// Steps of several files, that no function held: where they belong is a choice.
    pub choice: bool,
}

/// What may be asked with the name.
#[derive(Default)]
pub struct Asks {
    pub values: Vec<String>,
    /// The values that differ between the places, now parameters.
    pub differs: Vec<String>,
    pub said: bool,
    pub ends: Option<String>,
    pub gives: Vec<String>,
}

/// The longest stretch the two have in common.
pub fn common<'a>(a: &Run<'a>, b: &Run<'a>, early: bool) -> Option<(Run<'a>, Run<'a>)> {
    if a.functions().is_empty() || b.functions().is_empty() {
        return None;
    }
    let known = (bindings(a), bindings(b));
    if a.whole {
        return similar(a, b, &known).then(|| (a.clone(), b.clone()));
    }
    let (ma, mb) = (a.moves(early), b.moves(early));
    // It leaves the same way everywhere.
    let one = |r: Run| !early || !r.may_leave() || exits::exits(&r).is_some();
    // By the code in them: one block may be worth more than three statements.
    let size = |i: usize, n: usize| a.nodes[i..i + n].iter().map(|id| a.text.tree.node(*id).size).sum::<u32>();
    let mut best = (0, 0, 0);
    for i in 0..a.nodes.len() {
        for j in 0..b.nodes.len() {
            let most = (a.nodes.len() - i).min(b.nodes.len() - j);
            let mut n = 0;
            while n < most && ma[i + n] && mb[j + n] && one(a.cut(i, n + 1)) && one(b.cut(j, n + 1)) && similar(&a.cut(i, n + 1), &b.cut(j, n + 1), &known) {
                n += 1;
            }
            if size(i, n) > size(best.1, best.0) {
                best = (n, i, j);
            }
        }
    }
    let (mut n, i, j) = best;
    // What the rest starts from belongs to the rest: `found = []`.
    while n > 1 && starts(a.text, a.nodes[i + n - 1]) {
        n -= 1;
    }
    (n > 0).then(|| (a.cut(i, n), b.cut(j, n)))
}

/// Go: `other = 4` in `const ( first = 3; other = 4 )` is no statement.
fn grouped(text: &Text, id: NodeId) -> bool {
    let start = text.tree.node(id).start as usize;
    let own = slice(text, id);
    text.tree.lang == Lang::Go && text.tree.node(id).kind == Kind::Let && !own.contains(":=") && !own.starts_with("var") && !own.starts_with("const")
        && text.source[line_start(&text.source, start)..start].trim().is_empty()
}

/// A variable that gets its first value, an empty or a plain one.
fn starts(text: &Text, id: NodeId) -> bool {
    let tree = &text.tree;
    let n = tree.node(id);
    let plain = |v: NodeId| match tree.node(v).kind {
        Kind::Literal => true,
        Kind::List | Kind::Map | Kind::Set => tree.children(v).next().is_none(),
        _ => false,
    };
    matches!(n.kind, Kind::Let | Kind::Assign) && n.op == Op::None && tree.child(id, Role::Value).is_some_and(plain)
}

/// Blocks looked at in one function.
const BLOCKS: usize = 24;

/// For each of these bodies, the block of it that has most in common with one of
/// the first.
pub fn inside<'a>(runs: &[Run<'a>]) -> Vec<Run<'a>> {
    let blocks = |r: &Run<'a>| -> Vec<Run<'a>> {
        let tree = &r.text.tree;
        r.all().filter(|id| tree.node(*id).kind == Kind::Block && r.outside_function(*id))
            .map(|id| Run { text: r.text, nodes: tree.children(id).collect(), whole: false, names: Rc::default() })
            .filter(|b| !b.nodes.is_empty() && b.lines() > ALONE).take(BLOCKS).collect()
    };
    let size = |r: &Run| r.nodes.iter().map(|n| r.text.tree.node(*n).size).sum::<u32>();
    let all: Vec<Vec<Run>> = runs.iter().map(blocks).collect();
    let Some((first, others)) = all.split_first() else { return Vec::new() };
    let mut best: Option<(u32, &Run, &Run)> = None;
    for a in first {
        for b in others.iter().flatten() {
            let found = [false, true].into_iter().filter_map(|early| common(a, b, early)).map(|(x, _)| size(&x)).max().unwrap_or(0);
            if found > best.map_or(0, |b| b.0) {
                best = Some((found, a, b));
            }
        }
    }
    best.map_or(Vec::new(), |(_, a, b)| vec![a.clone(), b.clone()])
}

/// The same stretch in one more place.
pub fn again<'a>(base: &Run<'a>, r: &Run<'a>, early: bool) -> Option<Run<'a>> {
    let n = base.nodes.len();
    let known = (bindings(base), bindings(r));
    if base.whole {
        return similar(base, r, &known).then(|| r.clone());
    }
    let moves = r.moves(early);
    (0..(r.nodes.len() + 1).saturating_sub(n))
        .find(|i| moves[*i..i + n].iter().all(|m| *m) && similar(base, &r.cut(*i, n), &known))
        .map(|i| r.cut(i, n))
}

/// Blocks of a file where the same lines are looked for.
const LOOKED: usize = 2000;

/// The same statements anywhere else in the files of these.
pub fn others<'a>(chosen: &mut Vec<Run<'a>>, early: bool) {
    let base = chosen[0].clone();
    if base.whole {
        return;
    }
    let shape = |t: &Text, n: NodeId| (t.tree.node(n).kind, t.tree.node(n).size);
    let first: Vec<_> = base.nodes.iter().map(|n| shape(base.text, *n)).collect();
    // One call over and over: it is found again everywhere, cut anywhere.
    let (from, to) = base.span();
    if first.iter().all(|f| *f == first[0]) || base.text.source[from..to].lines().count() < 3 {
        return;
    }
    let mut texts: Vec<&'a Text> = Vec::new();
    for r in chosen.iter() {
        if !texts.iter().any(|t| t.path == r.text.path) { texts.push(r.text); }
    }
    for text in texts {
        let tree = &text.tree;
        for block in (0..tree.nodes.len() as NodeId).filter(|b| tree.node(*b).kind == Kind::Block).take(LOOKED) {
            let nodes: Vec<NodeId> = tree.children(block).collect();
            for i in 0..(nodes.len() + 1).saturating_sub(first.len()) {
                if !first.iter().zip(&nodes[i..]).all(|(f, n)| *f == shape(text, *n)) {
                    continue;
                }
                let whole = Run { text, nodes: nodes.clone(), whole: false, names: Rc::default() };
                let one = whole.cut(i, first.len());
                if one.functions().is_empty() || chosen.iter().any(|c| c.meets(&one)) || !whole.moves(early)[i..i + first.len()].iter().all(|m| *m) {
                    continue;
                }
                if similar(&base, &one, &(bindings(&base), bindings(&one))) {
                    chosen.push(one);
                }
            }
        }
    }
}

/// `known`: the variables of the functions around each.
fn similar(a: &Run, b: &Run, (ba, bb): &(Rc<HashSet<String>>, Rc<HashSet<String>>)) -> bool {
    let x = Side { text: a.text, roots: &a.nodes, bound: ba, own: "" };
    let y = Side { text: b.text, roots: &b.nodes, bound: bb, own: "" };
    align(x, y).is_some_and(|al| Values::new(a.text).fits(&al.holes, b.text))
}

fn bindings(r: &Run) -> Rc<HashSet<String>> {
    r.names.get_or_init(|| Rc::new(variables(r.text, &r.functions()))).clone()
}

/// Not the functions around: `inside(bag)` in `inside` is no `strictly(bag)`.
fn variables(text: &Text, functions: &[NodeId]) -> HashSet<String> {
    let tree = &text.tree;
    let Some(first) = functions.first() else { return HashSet::new() };
    let own = bound(text, &tree.children(*first).collect::<Vec<_>>());
    let mut out = bound(text, functions);
    out.retain(|n| own.contains(n) || !functions.iter().any(|g| tree.name(*g) == n));
    out
}

pub fn declared(facts: &Facts, name: &str, ty: &str) -> String {
    let spaced = if ty.ends_with(['*', '&']) { facts.param.replace("{type} ", "{type}") } else { facts.param.to_owned() };
    spaced.replace("{name}", name).replace("{type}", ty)
}

pub fn extract(project: &Project, runs: &[Run], title: &str) -> Result<Extracted, String> {
    written(project, runs, title, false)
}

/// An import statement: `import` or `use`, or a `require` held by a name.
pub(crate) fn import_of(text: &Text, id: NodeId) -> bool {
    let tree = &text.tree;
    if tree.node(id).kind == Kind::Import {
        return true;
    }
    if tree.node(id).kind != Kind::Let {
        return false;
    }
    tree.child(id, Role::Value).is_some_and(|value| tree.node(value).kind == Kind::Call && tree.child(value, Role::Callee).is_some_and(|c| tree.name(c) == "require"))
}

/// `settled`: the function goes to the file of the first.
fn written(project: &Project, runs: &[Run], title: &str, settled: bool) -> Result<Extracted, String> {
    project.asked.take();
    // Imports at the head of a piece stay in the function: what follows the
    // piece may still read what they bind, and the helper takes the imports
    // it needs itself. A piece that reads one is refused below, where the
    // names around it are checked.
    let trimmed: Vec<Run> = {
        let mut out = runs.to_vec();
        while out.iter().all(|r| !r.whole && r.nodes.len() > 1 && r.nodes.first().is_some_and(|f| import_of(r.text, *f))) {
            for r in &mut out {
                r.nodes.remove(0);
            }
        }
        out
    };
    let runs = &trimmed[..];
    let base = &runs[0];
    let (text, tree) = (base.text, &base.text.tree);
    let (lang, facts) = (tree.lang, facts(tree.lang));
    if let Some((n, _)) = project.chosen.borrow().as_ref().filter(|_| lang == Lang::Cpp).and_then(|c| c.types.iter().find(|t| words(t.1).any(|w| w == "auto"))) {
        return Err(format!("`auto` does not say what `{n}` is: give its type"));
    }
    let source = &text.source;
    let away = |r: &Run| r.text.path != text.path;
    let across = runs.iter().any(away);
    if let Some(home) = project.chosen.borrow().as_ref().and_then(|c| c.home.clone()).filter(|h| across && !settled && !place::shares(lang) && text.path != *h) {
        // Only a file that has them can hold them there.
        let mut turned = runs.to_vec();
        turned.rotate_left(runs.iter().position(|r| r.text.path == home).ok_or_else(|| format!("{home} is not one of the files that have it"))?);
        return written(project, &turned, title, true);
    }
    if across && !settled && !place::shares(lang) {
        // Among those that call it: where most of them are, then where what it handles is declared.
        let suits = |r: &Run| {
            let own: HashSet<&str> = r.text.tree.tops().into_iter().map(|c| r.text.tree.name(c)).filter(|n| !n.is_empty()).collect();
            let used: HashSet<&str> = words(&source[base.span().0..base.span().1]).chain(base.functions().into_iter().flat_map(|f| tree.with_role(f, Role::Param)).flat_map(|p| words(slice(text, p)))).collect();
            (runs.iter().filter(|o| o.text.path == r.text.path).count(), own.intersection(&used).count())
        };
        let mine = suits(base);
        if let Some(i) = (1..runs.len()).filter(|i| suits(&runs[*i]) > mine).max_by_key(|i| (suits(&runs[*i]), std::cmp::Reverse(*i))) {
            let mut turned = runs.to_vec();
            turned.rotate_left(i);
            let free = project.chosen.borrow().as_ref().is_none_or(|c| c.home.is_none());
            if let Some(done) = free.then(|| written(project, &turned, title, true).ok()).flatten() {
                return Ok(done);
            }
            project.asked.take();
        }
    }
    // Where the function goes: the innermost place that sees all of them.
    let script = matches!(lang, Lang::JavaScript | Lang::TypeScript);
    let around: Vec<Vec<NodeId>> = runs.iter().map(Run::around).collect();
    let host = *around[0]
        .iter()
        .find(|h| {
            let n = tree.node(**h);
            let holds = n.kind == Kind::Module || !across && n.kind == Kind::Block && (script && lang != Lang::Php || class_of(text, **h).is_some() || rspec(text, **h));
            holds && around.iter().zip(runs).all(|(a, r)| a.contains(h) && r.functions().iter().any(|f| *f > **h || r.text.path != text.path))
        })
        .ok_or("they are in two files")?;
    // What takes nothing of the function around it stands beside that function, not in it.
    let host = if script && !across && !sci_dup::is_test(&text.path) && tree.node(host).kind == Kind::Block && class_of(text, host).is_none() && !base.all().any(|n| matches!(tree.node(n).kind, Kind::This | Kind::Super)) {
        let outer: Vec<NodeId> = base.functions().into_iter().filter(|f| *f < host).collect();
        let mut near = bound(text, &outer);
        // A type declared in it, or its `<T>`.
        near.extend(outer.last().into_iter().flat_map(|f| tree.subtree(*f)).filter(|n| tree.node(*n).kind == Kind::Class).map(|n| tree.name(n).to_owned()));
        near.extend(outer.iter().flat_map(|f| tree.with_role(*f, Role::TypeParam)).map(|n| tree.name(n).to_owned()));
        let types = |r: &Run| r.all().filter(|n| matches!(r.text.tree.node(*n).kind, Kind::Type | Kind::Name)).any(|n| words(slice(r.text, n)).any(|w| near.contains(w) && w.starts_with(char::is_uppercase)));
        let alone = !runs.iter().any(types) && runs.iter().all(|r| {
            let inner: Vec<NodeId> = r.functions().into_iter().filter(|f| *f > host).collect();
            !free(r.text, &r.nodes, &variables(r.text, &inner)).iter().any(|n| near.contains(n))
        });
        if alone { 0 } else { host }
    } else {
        host
    };
    let class = class_of(text, host).filter(|c| tree.node(*c).op != Op::Namespace || lang == Lang::Ruby);
    // Only what the trait has.
    let is_trait = |c: NodeId| {
        let start = tree.node(c).start as usize;
        words(source[start..tree.node(host).start as usize].split(" where").next().unwrap_or("")).any(|w| w == "for")
    };
    if lang == Lang::Swift && class.is_some_and(|c| tree.node(c).op == Op::Interface) {
        return Err("a protocol gives no private function".into());
    }
    if lang == Lang::Rust && class.is_some_and(is_trait) {
        return Err("only the functions of its trait may be there".into());
    }
    // A class written in another one has not its methods.
    if class.is_some() && runs.iter().any(|r| r.around().into_iter().find(|n| r.text.tree.node(*n).kind == Kind::Class && r.text.tree.node(*n).op != Op::Namespace) != class.filter(|c| tree.node(*c).op != Op::Namespace)) {
        return Err("they belong to two classes".into());
    }
    if matches!(lang, Lang::CSharp | Lang::Java) && class.is_none() {
        return Err("they belong to two classes".into());
    }

    // The functions between each run and that place.
    let inner: Vec<Vec<NodeId>> =
        runs.iter().map(|r| r.functions().into_iter().filter(|f| *f > host).collect()).collect();
    if inner.iter().any(Vec::is_empty) {
        return Err("it is not in a function".into());
    }
    // One place is `def self.x`, another plain `def`: a helper cannot be both.
    let helds: Vec<Held> = inner.iter().zip(runs.iter()).map(|(f, r)| Func::of(r.text, f[f.len() - 1]).map(|x| x.held).unwrap_or(Held::Free)).collect();
    let mut kinds: Vec<Held> = Vec::new();
    for h in &helds {
        if *h != Held::Free && !kinds.contains(h) { kinds.push(*h); }
    }
    if matches!(lang, Lang::Ruby | Lang::Php | Lang::Java | Lang::CSharp | Lang::JavaScript | Lang::TypeScript | Lang::Python | Lang::Kotlin | Lang::Swift) && kinds.len() > 1 {
        return Err("one has an object, the other not".into());
    }
    // A `module_function` method is of no singleton: it is a plain `def` that
    // the class also copies to itself, and what it calls bare must be one too.
    let ruby_singleton = lang == Lang::Ruby && class.is_some_and(|c| tree.node(c).op != Op::Impl)
        && helds.iter().any(|h| *h == Held::Static) && helds.iter().all(|h| *h == Held::Static || *h == Held::Free)
        && inner.iter().zip(runs.iter()).any(|(f, r)| {
            let g = f[f.len() - 1];
            slice(r.text, g).trim_start().starts_with("def self.") || in_singleton(&r.text.source, r.text.tree.node(g).start as usize)
        });
    // `mod tests { … }` sees nothing of what stands around it, and only tests are built with it.
    let module = |r: &Run| r.around().into_iter().any(|n| (n > host || away(r)) && r.text.tree.node(n).kind == Kind::Class && r.text.tree.node(n).op == Op::Namespace);
    if lang == Lang::Rust && runs.iter().any(module) {
        return Err("they are in modules that do not see one another".into());
    }
    let bounds: Vec<HashSet<String>> = runs.iter().zip(&inner).map(|(r, f)| variables(r.text, f)).collect();
    let side = |i: usize| Side { text: runs[i].text, roots: &runs[i].nodes, bound: &bounds[i], own: "" };
    let mut values = Values::new(text);
    let mut called = Vec::new();
    // Names of the files that are another thing in each: given as values.
    let mut sakes: HashSet<String> = HashSet::new();
    for (i, other) in runs.iter().enumerate().skip(1) {
        let mut al = align(side(0), side(i)).ok_or("the statements differ")?;
        if away(other) && place::shares(lang) {
            for (name, pairs) in namesakes(project, base, other, &free(text, &base.nodes, &bounds[0])) {
                al.holes.extend(pairs);
                sakes.insert(name);
            }
        }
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
    let early: Option<Vec<Vec<NodeId>>> = if base.whole { None } else { runs.iter().map(exits::exits).collect() };
    leaves(base, early.is_some())?;
    let named = |n: NodeId| tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).to_ascii_uppercase().contains("UNUSED"));
    let set = |n: NodeId| matches!(tree.node(n).kind, Kind::Let | Kind::Assign) && values.places().any(|p| text.parents[p as usize] == n);
    if !base.whole && base.nodes.iter().all(|n| tree.node(*n).kind == Kind::Call && named(*n) || base.nodes.len() == 1 && set(*n)) {
        return Err("a function would say no more than that".into());
    }
    // `emit(app, id, text);` in a function that takes these three.
    let given = |n: NodeId| tree.with_role(n, Role::Arg).all(|a| matches!(tree.node(a).kind, Kind::Name) || values.places().any(|p| p == a));
    if let (false, [n]) = (base.whole, &base.nodes[..]) {
        if tree.node(*n).kind == Kind::Call && tree.child(*n, Role::Callee).is_some_and(|c| tree.node(c).kind == Kind::Name && !values.places().any(|p| p == c)) && given(*n) {
            return Err("a function would say no more than that".into());
        }
    }
    for r in runs {
        surroundings(r, host)?;
    }
    if lang == Lang::Cpp && runs.iter().zip(&inner).any(|(r, f)| r.text.tree.name(f[f.len() - 1]).contains(['.', ':']) || r.text.tree.node(f[f.len() - 1]).is(flag::METHOD)) {
        // Nothing here tells a member from a function.
        let mut names: Vec<String> = free(text, &base.nodes, &bounds[0]).into_iter().collect();
        names.sort_unstable();
        for name in names {
            let shouted = !name.contains(char::is_lowercase);
            let declared = project.named(&name).any(|(u, f)| *u.path == *text.path && !f.path.contains('.')) || tree.tops().into_iter().any(|c| tree.name(c) == name);
            let typed = name.starts_with(char::is_uppercase) && project.named(&name).next().is_none() || matches!(&*name, "std" | "size_t" | "bool" | "int" | "auto" | "const" | "char" | "float" | "double");
            if !shouted && !declared && !typed {
                return Err(format!("`{name}` may belong to its object"));
            }
        }
    }
    let mut line_doubt: Option<String> = None;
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
            let top: HashSet<&str> = tree.tops().into_iter().map(|c| tree.name(c)).chain(tree.tops().into_iter().filter_map(|c| tree.child(c, Role::Target)).map(|t| tree.name(t))).collect();
            let known: HashSet<String> = tree.functions().map(|f| tree.name(f).to_owned()).chain(bound(text, &[0])).collect();
            if let Some(n) = free(text, &base.nodes, &bounds[0]).into_iter().filter(|n| known.contains(n) && !top.contains(n.as_str())).min() {
                return Err(format!("`{n}` may belong to its object"));
            }
        }
        for r in runs {
            if let Some(d) = macros(project, r)? {
                line_doubt = line_doubt.or(Some(d));
            }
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
            if let Some(name) = free(r.text, &r.nodes, &bindings(r)).into_iter().find(|n| given.contains(n) && !shouted(n) && !tree.tops().into_iter().any(|c| tree.name(c) == n) && project.named(n).next().is_none()) {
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
            // Few files write macros, many use them: only the first are opened, and not read as code.
            let rules = format!("macro_rules! {name}");
            let returns = project.holding("macro_rules").filter_map(|path| project.beside(path)).any(|source| {
                source.match_indices(&rules).any(|(i, _)| words(source[i..].split("\n}").next().unwrap_or("")).any(|w| w == "return"))
            });
            if returns {
                return Err(format!("the macro {name} may leave the function"));
            }
        }
    }
    for (r, f) in runs.iter().zip(&inner) {
        if moved::split(r) {
            return Err("it starts or ends in the middle of a declaration".into());
        }
        // Where nothing follows, the test ends all the same.
        if let Some(name) = moved::fatal(r).filter(|_| !exits::last(r, f[0])) {
            return Err(format!("`{name}` would end the new function, not the test"));
        }
        if let Some(what) = held_open(r) {
            return Err(format!("`{what}` closes what it opens when the function ends"));
        }
        if valued(r) {
            return Err("its last value is what the code around it gives".into());
        }
    }
    if class.is_none() && matches!(lang, Lang::Swift | Lang::Kotlin) {
        for (r, b) in runs.iter().zip(&bounds) {
            if let Some(n) = member(project, r, b) {
                return Err(format!("`{n}` may belong to its object"));
            }
        }
    }
    if lang == Lang::Swift {
        for (r, f) in runs.iter().zip(&inner) {
            swift::movable(project, r, f, class)?;
        }
    }
    if across {
        let mut names = free(text, &base.nodes, &bounds[0]);
        names.retain(|n| !sakes.contains(n));
        if base.whole {
            // What it takes and gives is of a type of its file.
            let head = tree.node(inner[0][0]);
            let types = tree.subtree(inner[0][0]).filter(|id| tree.node(*id).kind == Kind::Type && tree.node(*id).start < tree.node(base.nodes[0]).start.max(head.start));
            names.extend(types.flat_map(|id| words(tree.name(id))).filter(|w| !bounds[0].contains(*w)).map(str::to_owned));
        }
        // PHP converts what it is given, or not; Go may leave the file out.
        let strict = |r: &Run| r.text.source.contains("strict_types=1");
        if lang == Lang::Php && runs.iter().any(|r| strict(r) != strict(base)) || lang == Lang::Go && source.contains("//go:build") {
            return Err("the two files are not built the same".into());
        }
        for r in runs.iter().filter(|r| away(r)) {
            project.stands(lang, &r.text.source[r.span().0..r.span().1], &text.path, &r.text.path)?;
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
    // Go: where the error is declared again.
    let mut anew: Vec<Edit> = Vec::new();
    if lang == Lang::Go && !base.whole {
        let own = |i: usize, n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        let over: Vec<String> = outputs.iter().filter(|n| runs.iter().enumerate().all(|(i, r)| fresh(r, &own(i, n)) && moved::ended(r, &own(i, n)))).cloned().collect();
        for (n, (i, r)) in over.iter().flat_map(|n| runs.iter().enumerate().map(move |r| (n, r))) {
            let n = own(i, n);
            let set = moved::renewed(r, &n).ok_or_else(|| format!("the test ends when `{n}` is an error, and it is used again after"))?;
            anew.extend(set.map(|at| Edit { path: r.text.path.clone(), start: at, end: at, text: ":".into() }));
        }
        outputs.retain(|o| !over.contains(o));
        wanted.iter_mut().for_each(|w| w.retain(|o| !over.contains(o)));
    }
    // `beforeEach(() => { clock = 0; })`: another `clock` would be set, long after.
    if let Some(n) = bare.iter().find(|n| !base.whole && postponed(base, n, false)).or_else(|| outputs.iter().find(|n| !base.whole && script && postponed(base, n, true))) {
        return Err(format!("a function that it keeps for later sets `{n}`"));
    }
    // `return` alone where nothing follows anyway: the call takes the place of all of it.
    let over = !base.whole && outputs.is_empty() && early.as_ref().is_some_and(|e| {
        runs.iter().zip(&inner).enumerate().all(|(i, (r, f))| e[i].iter().all(|x| exits::said(r, *x) == "return") && exits::last(r, f[0]))
    });
    let early = early.filter(|_| !over);
    let ends = tree.node(base.nodes[base.nodes.len() - 1]).kind == Kind::Return;
    if !base.whole && !over && early.is_none() && has_return(base) {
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
    let returns = !over && early.is_none() && has_return(base);
    if lang == Lang::Rust && !base.whole && !returns {
        for (r, id) in runs.iter().flat_map(|r| r.all().map(move |id| (r, id))) {
            if let Some(name) = may_leave(project, r.text, id) {
                return Err(format!("the macro {name} may leave the function"));
            }
        }
    }
    // `(x) => ({ … })`: without its brackets it would be a block.
    if runs.iter().any(|r| r.bodied() && r.text.source[..r.span().0].trim_end().ends_with('(')) {
        return Err("the value it gives is written between brackets".into());
    }
    if returns {
        // Declared outside of the function that ends here: only the next call reads it.
        if let Some(n) = outputs.first() {
            return Err(format!("it returns, and also changes `{n}`, that the next call reads"));
        }
    }
    // How each place knows that it has to leave.
    let mut full = true;
    if let Some(early) = &early {
        if outputs.len() > 1 {
            return Err("it leaves early and gives several values".into());
        }
        for (i, r) in runs.iter().enumerate() {
            let Some(o) = outputs.first() else { break };
            let own = if i == 0 { o } else { called[i - 1].get(o).unwrap_or(o) };
            full &= exits::sure(r, own, &early[i]).ok_or_else(|| format!("it leaves early, and `{own}` may be nothing"))? == Sure::Full;
            let next = r.text.tree.node(early[i][0]).kind == Kind::Continue;
            if next && !(script && fresh(r, own)) && !exits::forgotten(r, inner[i][0], own) {
                return Err(format!("`{own}` is read after the loop"));
            }
        }
    }
    if outputs.len() > OUTPUTS || outputs.len() > 1 && facts.tuple.is_none() {
        return Err(format!("it gives {} values", outputs.len()));
    }
    // C++: variables of somebody else, that the function takes as they are.
    let mut shared: HashSet<String> = HashSet::new();
    for (i, (r, f)) in runs.iter().zip(&inner).enumerate() {
        let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        let given: HashSet<String> = outputs.iter().map(own).collect();
        let mut names: Vec<&str> = r.all().filter(|id| r.text.tree.node(*id).kind == Kind::Name).map(|id| r.text.tree.name(id)).collect();
        names.sort_unstable();
        names.dedup();
        for n in names {
            if fresh(r, n) || !outside::written(r, n) {
                continue;
            }
            // All of a function goes with what it declares.
            let Some(seen) = outside::seen(r.text, f[f.len() - 1], n).filter(|s| !r.whole || *s == Seen::Lent) else { continue };
            let ours = inputs.iter().find(|k| own(k) == n);
            match (lang, ours) {
                (Lang::Cpp, Some(ours)) if seen == Seen::Lent => { shared.insert(ours.clone()); }
                // What is given back is set again by who calls.
                _ if given.contains(n) && !outside::inside(r, n) => {}
                _ => return Err(format!("it changes `{n}`, that is seen outside of its function")),
            }
        }
    }
    outputs.retain(|o| !shared.contains(o));
    wanted.iter_mut().for_each(|w| w.retain(|o| !shared.contains(o)));
    if let Some(name) = moved::filled_differently(project, lang, &runs.iter().map(|r| { let (a, b) = r.span(); &r.text.source[a..b] }).collect::<Vec<_>>()) {
        return Err(format!("its own `static` is filled with different values at each place: `{name}`"));
    }
    // A local declared in the cut and read after it would not be there: what the cut took away stays needed.
    for (i, (r, f)) in runs.iter().zip(&inner).enumerate() {
        let (from, to) = r.range();
        let (tree, _) = (&r.text.tree, &r.text.source);
        let func = f[f.len() - 1];
        let before: HashSet<&str> = tree.subtree(func).filter(|id| *id < from).flat_map(|id| match tree.node(id).kind {
            Kind::Let => tree.with_role(id, Role::Target).flat_map(|t| names(r.text, t)).map(move |t| tree.name(t)).collect::<Vec<_>>(),
            Kind::Param => vec![tree.name(id)],
            _ => Vec::new(),
        }).collect();
        let given: HashSet<String> = outputs.iter().map(|o| if i == 0 { o.clone() } else { called[i - 1].get(o).cloned().unwrap_or(o.clone()) }).collect();
        // What a loop, a block or a function inside the cut declares ends with it; in Python, Ruby and PHP only a function does.
        let leaky = matches!(lang, Lang::Python | Lang::Ruby | Lang::Php);
        let inside = |id: NodeId| {
            let mut at = id;
            while at != NONE && !r.nodes.contains(&at) {
                at = r.text.parents[at as usize];
                if at != NONE && (tree.node(at).kind == Kind::Function || !leaky && matches!(tree.node(at).kind, Kind::Block | Kind::Loop | Kind::If | Kind::Case | Kind::Try)) {
                    return true;
                }
            }
            false
        };
        let mut declared: Vec<&str> = (from..to).filter(|id| tree.node(*id).kind == Kind::Let && !inside(*id)).flat_map(|id| tree.with_role(id, Role::Target)).flat_map(|id| names(r.text, id)).map(|t| tree.name(t)).filter(|n| *n != "_" && !given.contains(*n) && !before.contains(n)).collect();
        declared.sort_unstable();
        declared.dedup();
        for name in declared {
            let first = tree.subtree(func).find(|id| *id >= to && tree.node(*id).kind == Kind::Name && tree.name(*id) == name);
            if let Some(id) = first {
                // Written again before it is read, alone or with others: `n, err := …`, `err = …`.
                let set = tree.subtree(func).filter(|n| *n >= to && matches!(tree.node(*n).kind, Kind::Let | Kind::Assign) && tree.node(*n).op == Op::None)
                    .any(|n| tree.with_role(n, Role::Target).any(|t| names(r.text, t).into_iter().any(|t| t == id)));
                if !set {
                    return Err(format!("`{name}` is read after this, and is declared in it"));
                }
            }
        }
    }
    for n in &shared {
        let theirs = |i: usize| if i == 0 { n } else { called[i - 1].get(n).unwrap_or(n) };
        if (0..runs.len()).any(|i| outside::seen(runs[i].text, inner[i][inner[i].len() - 1], theirs(i)) != Some(Seen::Lent)) {
            return Err(format!("it changes `{n}`, that is seen outside of its function in one place and not in another"));
        }
    }
    let taken: Vec<String> = bounds.iter().flatten().cloned()
        .chain(base.all().filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n).to_owned()))
        .filter(|n| !sakes.contains(n)).collect();
    let mut holes = values.parameters(project, &taken)?;
    // Each place says by itself what it leaves with.
    let leaving = |p: &NodeId| early.iter().flat_map(|e| &e[0]).any(|x| tree.subtree(*x).contains(p));
    holes.iter_mut().for_each(|h| h.places.retain(|p| !leaving(p)));
    holes.retain(|h| !h.places.is_empty());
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
        // A parameter of these is never set again.
        let set_again = matches!(lang, Lang::Swift | Lang::Kotlin) && base.all().any(|id| {
            id != target && tree.node(id).kind == Kind::Name && tree.name(id) == name && (tree.node(id).role == Role::Target || lang == Lang::Swift && swift::changes(text, id))
        });
        if first && alone && typed && !set_again && !inputs.contains(&name) && !bare.contains(&name) && end < base.span().1 {
            hole.name = name;
            hole.vague = false;
            gone.push((start, end, String::new()));
        }
    }

    // What a person is told comes last.
    holes.sort_by_key(|h| h.name == "message");

    // `On("Test_One", …)` in Test_One: what is called may look for the caller by this name.
    if lang == Lang::Go && runs.iter().zip(&inner).enumerate().any(|(i, (r, f))| holes.iter().any(|h| h.values[i].trim_matches('"') == r.text.tree.name(f[f.len() - 1]))) {
        return Err("it says the name of its function".into());
    }

    let theirs = |i: usize, n: &str| if i == 0 { n.to_owned() } else { called[i - 1].get(n).cloned().unwrap_or(n.to_owned()) };
    for (i, (r, f)) in runs.iter().zip(&inner).enumerate() {
        let given: Vec<String> = outputs.iter().map(|o| theirs(i, o)).collect();
        if let Some((name, n)) = moved::wanted_by_macro(project, r, f[f.len() - 1], &given) {
            return Err(format!("the macro {name} names `{n}` after it"));
        }
    }
    if base.all().any(|n| tree.node(n).kind == Kind::Name && inputs.iter().any(|i| i == tree.name(n)) && moved::lasting(text, n)) {
        return Err("its own `static` is filled with what it is given, once for all the places".into());
    }
    let chosen = |n: &str| project.chosen.borrow().as_ref().is_some_and(|h| h.values.get(n).is_some_and(|new| new != n));
    for n in moved::named_by_exception(base) {
        let differs = (1..runs.len()).any(|i| theirs(i, n) != n) || chosen(n);
        if inputs.iter().any(|i| i == n) && differs || holes.iter().any(|h| h.name == n || h.places.iter().any(|p| tree.subtree(*p).any(|x| tree.node(x).kind == Kind::Name && tree.name(x) == n))) {
            return Err(format!("an exception names `{n}`, that has another name for another caller"));
        }
    }
    // `EXPECT_(…, "this place")`: every place would tell the line of the new function.
    if lang == Lang::Cpp {
        'line: for id in base.all().filter(|n| tree.node(*n).kind == Kind::Call) {
            let Some(callee) = tree.child(id, Role::Callee).map(|c| tree.name(c)) else { continue };
            let tells = callee.starts_with("EXPECT") || callee.starts_with("ASSERT_") || matches!(callee, "FAIL" | "GTEST_FAIL") || callee.starts_with("GTEST_SKIP");
            if tells && holes.iter().flat_map(|h| &h.places).any(|p| tree.subtree(id).contains(p)) {
                line_doubt = line_doubt.or_else(|| Some(format!("`{callee}` tells a failure by its line: every place would tell the same line")));
                break 'line;
            }
        }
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
    let mut me = receiver(text, inner[0][inner[0].len() - 1], class.is_some());
    let mut replaced: Option<String> = None;
    if let Some(own) = me.clone().filter(|own| lang == Lang::Go && inputs.contains(own)) {
        // Methods of two types: a function takes what they read of their object.
        let outer = |i: usize| inner[i][inner[i].len() - 1];
        let ty = |i: usize| {
            let t = &runs[i].text.tree;
            t.with_role(outer(i), Role::Param).next().and_then(|p| t.child(p, Role::Type)).map(|t| slice(runs[i].text, t).to_owned())
        };
        let held = |i: usize| receiver(runs[i].text, outer(i), false);
        if (1..runs.len()).any(|i| held(i).is_none() || ty(i) != ty(0)) {
            let called_on = |p: &NodeId| { let up = tree.node(text.parents[*p as usize]); up.kind == Kind::Member || up.op == Op::Ref };
            let small = |n: &str| n[..1].to_lowercase() + &n[1..];
            let all = read_of(base, &own).filter(|all| {
                all.len() < 3 && inputs.len() - 1 + all.len() + holes.len() <= INPUTS && all.iter().all(|(n, p)| !taken.contains(&small(n)) && !crate::holes::reserved(lang, &small(n)) && !p.iter().any(called_on))
            }).ok_or("they are methods of two types")?;
            for (name, places) in all {
                let types: Vec<Option<String>> = (0..runs.len()).map(|i| project.field(runs[i].text, ty(i)?.trim_start_matches('*'), &name)).collect();
                let near = runs.iter().all(|r| crate::project::directory(&r.text.path) == crate::project::directory(&text.path));
                if near && types.iter().flatten().any(|t| types[0].as_ref().is_some_and(|f| f != t)) {
                    return Err(format!("`{name}` has two types"));
                }
                let known = types[0].clone().filter(|t| types.iter().all(|o| o.as_ref() == Some(t)));
                let theirs = |i: usize| if i == 0 { Some(own.clone()) } else { held(i) };
                let values: Option<Vec<String>> = (0..runs.len()).map(|i| theirs(i).map(|o| format!("{o}.{name}"))).collect();
                holes.push(crate::holes::Hole { values: values.ok_or("they are methods of two types")?, name: small(&name), places, ty: known, vague: false });
            }
            inputs.retain(|n| *n != own);
            replaced = me.take();
        }
    }
    let method = class.is_some() || rspec(text, host);
    // PHP writes `self::` where there is no object.
    let this = |n: NodeId| tree.node(n).kind == Kind::This && (lang != Lang::Php || slice(text, n) == "$this");
    let object = match &me {
        Some(name) => inputs.contains(name) || base.all().any(|n| this(n) && lang != Lang::Python),
        // C# does not write it.
        None if matches!(lang, Lang::CSharp | Lang::Java) || lang == Lang::Swift && class.is_some() => !inner.iter().zip(runs).any(|(f, r)| r.text.tree.node(f[f.len() - 1]).is(flag::STATIC)),
        None => base.all().any(|n| this(n) || tree.node(n).kind == Kind::Super),
    };
    let object = object && !(matches!(lang, Lang::CSharp | Lang::Java) && class.is_some_and(|c| runs.iter().zip(&bounds).all(|(r, b)| alone(project, r, b, tree.name(c)))));
    // `self.x` inside `def self.y` is the class, not an object.
    let object = object && !ruby_singleton;
    // There `this` is the class: a method of its objects is not found by it.
    if object && matches!(lang, Lang::JavaScript | Lang::TypeScript) && inner.iter().zip(runs).any(|(f, r)| r.text.tree.node(f[f.len() - 1]).is(flag::STATIC)) {
        return Err("it needs an object it is not given".into());
    }
    if lang == Lang::Kotlin {
        for (r, f) in runs.iter().zip(&inner) {
            crate::jvm::kotlin(r.text, f, &r.nodes, &inputs)?;
        }
    }
    let throws = if lang == Lang::Java { crate::jvm::throws(project, &runs.iter().zip(&inner).map(|(r, f)| (r, f[0])).collect::<Vec<_>>())? } else { String::new() };
    // `if (c) { a(); b(); } else { a(); b(); }`: what is said twice there is said once without the question.
    let arm = |r: &Run| {
        let t = &r.text.tree;
        let block = r.text.parents[r.nodes[0] as usize];
        let whole = t.node(block).kind == Kind::Block && t.children(block).count() == r.nodes.len() && matches!(t.node(block).role, Role::Then | Role::Else);
        whole.then(|| r.text.parents[block as usize])
    };
    if holes.is_empty() && runs.len() == 2 && runs[0].text.path == runs[1].text.path && arm(&runs[0]).is_some_and(|a| arm(&runs[1]) == Some(a)) {
        return Err("both branches of one `if` do it: the question changes nothing".into());
    }
    if base.all().any(|n| CALLERS.contains(&tree.name(n))) {
        return Err("it looks at who calls it".into());
    }
    if base.all().any(|n| tree.node(n).kind == Kind::Super || tree.node(n).kind == Kind::Name && matches!(tree.name(n), "arguments" | "super")) {
        return Err("it depends on the function around it".into());
    }
    inputs.retain(|n| Some(n) != me.as_ref());
    // `self` of two classes: the function outside of them takes what it reads of it.
    let mut stranger = None;
    if lang == Lang::Python && class.is_none() {
        let outer = inner[0][inner[0].len() - 1];
        let of_class = tree.node(text.parents[outer as usize]).kind == Kind::Block && tree.node(text.parents[text.parents[outer as usize] as usize]).kind == Kind::Class
            || tree.node(text.parents[outer as usize]).kind == Kind::Class;
        if let Some(own) = receiver(text, outer, of_class).filter(|n| inputs.contains(n)) {
            match read_of(base, &own).filter(|all| all.len() < 3 && all.iter().all(|(n, _)| !taken.contains(n)) && inputs.len() - 1 + all.len() + holes.len() <= INPUTS) {
                Some(all) => {
                    inputs.retain(|n| *n != own);
                    let theirs = |i: usize| if i == 0 { own.clone() } else { called[i - 1].get(&own).cloned().unwrap_or(own.clone()) };
                    holes.extend(all.into_iter().map(|(name, places)| crate::holes::Hole {
                        values: (0..runs.len()).map(|i| format!("{}.{name}", theirs(i))).collect(), name, places, ty: None, vague: false,
                    }));
                }
                None if sets_of(base, &own) => return Err(format!("it sets what `{own}` holds, outside of its class")),
                None => stranger = Some(format!("it would take `{own}` outside of its class")),
            }
        }
    }
    // One thing read of an object: that is what is given, not the object.
    if matches!(lang, Lang::Python | Lang::JavaScript) && !base.whole {
        for n in inputs.clone() {
            let Some(all) = read_of(base, &n).filter(|all| all.len() == 1 && all[0].1.iter().any(|p| always(base, *p))) else { continue };
            let (name, places) = all.into_iter().next().unwrap_or_default();
            if Some(&n) == me.as_ref() || taken.contains(&name) || holes.iter().any(|h| h.name == name) || crate::name::loose(&name) || crate::name::thin(&name) {
                continue;
            }
            inputs.retain(|i| *i != n);
            let theirs = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(&n).cloned().unwrap_or(n.clone()) };
            holes.push(crate::holes::Hole { values: (0..runs.len()).map(|i| format!("{}.{name}", theirs(i))).collect(), name, places, ty: None, vague: false });
        }
    }
    // `ORDER`, that each place declares above these lines.
    let constant = |i: usize, n: &str| {
        let tree = &runs[i].text.tree;
        let mut all = tree.subtree(inner[i][inner[i].len() - 1]).filter(|id| matches!(tree.node(*id).kind, Kind::Let | Kind::Assign) && tree.child(*id, Role::Target).is_some_and(|t| tree.name(t) == n));
        let value = all.next().and_then(|l| tree.child(l, Role::Value)).filter(|_| all.next().is_none())?;
        tree.subtree(value).all(|v| matches!(tree.node(v).kind, Kind::Literal | Kind::List | Kind::Tuple | Kind::Map | Kind::Entry | Kind::Item | Kind::Unary)).then(|| slice(runs[i].text, value))
    };
    let upper = |n: &str| n.len() > 2 && n.contains(char::is_alphabetic) && !n.contains(char::is_lowercase);
    if let Some(n) = inputs.iter().find(|n| upper(n) && constant(0, n).is_some_and(|v| (1..runs.len()).all(|i| called[i - 1].get(*n) == Some(*n) && constant(i, n) == Some(v)))) {
        return Err(format!("`{n}` is a constant that each place declares: it goes beside the function, not to it"));
    }
    // `total = add(item, total)`: only what it adds is its work.
    let tally = |n: &&String| {
        let own: Vec<NodeId> = base.all().filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == **n).collect();
        !own.is_empty() && own.iter().all(|id| {
            let up = tree.node(text.parents[*id as usize]);
            tree.node(*id).role == Role::Target && up.kind == Kind::Assign && matches!(up.op, Op::Add | Op::Sub)
        })
    };
    if let Some(n) = outputs.iter().filter(|n| !base.whole && inputs.contains(n)).find(tally) {
        return Err(format!("it is given `{n}` and gives it back with more"));
    }
    for (i, r) in runs.iter().enumerate().filter(|(_, r)| !r.whole) {
        let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        if let Some(n) = by_macro(r, inner[i][0], &inputs.iter().map(own).collect::<Vec<_>>()).filter(|_| matches!(lang, Lang::C | Lang::Cpp)) {
            return Err(format!("`{n}` is declared by a macro"));
        }
        // `char text[32]; … return text;`: C gives the address of what ends there.
        if let Some(n) = outputs.iter().find(|n| matches!(lang, Lang::C | Lang::Cpp) && own::array(r, &own(n))) {
            return Err(format!("`{n}` is an array, that ends with it"));
        }
        if let Some(n) = own::dangling(project, r, &outputs.iter().map(own).collect::<Vec<_>>()) {
            return Err(format!("what it gives points into `{n}`, that ends with it"));
        }
        if let Some(n) = own::freed(project, r, &inner[i], &outputs.iter().map(own).collect::<Vec<_>>()) {
            return Err(format!("`{n}` ends with its function, and what follows still needs it"));
        }
    }
    // In the order the function around has them.
    let signature: Vec<&str> = inner[0].iter().flat_map(|f| tree.with_role(*f, Role::Param)).map(|p| tree.name(p)).collect();
    inputs.sort_by_key(|n| signature.iter().position(|p| p == n).unwrap_or(signature.len()));
    for (i, r) in runs.iter().enumerate() {
        let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        if let Some(n) = inputs.iter().chain(&outputs).find(|n| meanwhile(r, &inner[i], &own(n))) {
            return Err(format!("another function changes or reads `{n}` meanwhile"));
        }
    }
    let differs: Vec<NodeId> = holes.iter().flat_map(|h| &h.places).flat_map(|p| tree.subtree(*p)).collect();
    if let Some(n) = hidden(base, inner[0][0], &inputs, &differs) {
        return Err(format!("only the function around it knows `{n}`"));
    }
    if lang == Lang::Php {
        // `preg_match($re, $text, $m)`: the call gives `$m` its value.
        let outer = inner[0][inner[0].len() - 1];
        let first = |n: &String| tree.subtree(outer).find(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == n);
        let head = |f: NodeId| &source[tree.node(f).start as usize..tree.child(f, Role::Body).map_or(tree.node(f).start, |b| tree.node(b).start) as usize];
        let given = |n: &String| inner[0].iter().any(|f| words(head(*f)).any(|w| w.trim_start_matches('$') == n));
        if let Some(n) = inputs.iter().find(|n| first(n).is_some_and(|id| (base.range().0..base.range().1).contains(&id)) && !given(n)) {
            return Err(format!("`{n}` has no value before it"));
        }
    }
    if matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Rust) {
        if let Some(n) = inputs.iter().find(|n| unset(base, inner[0][inner[0].len() - 1], n)) {
            return Err(format!("`{n}` may have no value yet"));
        }
        // `var request: Request`, set by what follows.
        let empty = |n: &&String| base.nodes.iter().any(|id| {
            let maybe = lang == Lang::Swift && tree.child(*id, Role::Type).is_some_and(|t| slice(text, t).trim_end().ends_with(['?', '!']));
            tree.node(*id).kind == Kind::Let && tree.child(*id, Role::Value).is_none() && !maybe && tree.with_role(*id, Role::Target).any(|t| tree.name(t) == **n)
        });
        let set = |n: &String| base.all().any(|id| tree.node(id).role == Role::Target && tree.name(id) == n && tree.node(text.parents[id as usize]).kind != Kind::Let);
        if let Some(n) = outputs.iter().filter(empty).find(|n| !set(n)) {
            return Err(format!("`{n}` may have no value yet"));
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
    if built && matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::TypeScript | Lang::Cpp) && base.all().any(own) {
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
    // `outcomes := …; seen := …`: beside each other, and nothing else.
    let apart_from = |id: &NodeId| {
        let targets: Vec<&str> = tree.with_role(*id, Role::Target).map(|t| tree.name(t)).collect();
        let reads = tree.with_role(*id, Role::Value).flat_map(|v| tree.subtree(v)).any(|n| tree.node(n).kind == Kind::Name && outputs.iter().any(|o| o == tree.name(n)));
        matches!(tree.node(*id).kind, Kind::Let | Kind::Assign) && tree.node(*id).op == Op::None && targets.len() == 1 && outputs.iter().any(|o| o == targets[0]) && !reads
    };
    if !base.whole && outputs.len() > 1 && base.nodes.len() == outputs.len() && base.nodes.iter().all(apart_from) {
        return Err("it gives several values that have nothing to do with each other".into());
    }
    // `const most = 200` is of the type of what it meets: given back, it is an `int`.
    let loose = |id: NodeId| {
        let n = tree.node(id);
        n.kind == Kind::Let && tree.child(id, Role::Type).is_none() && source[line_start(source, n.start as usize)..].trim_start().starts_with("const")
            && tree.with_role(id, Role::Target).any(|t| outputs.iter().any(|o| o == tree.name(t)))
    };
    // `f.run(request)` took it: it is there again only once it is set again.
    let taken = |n: &&String| {
        let set = base.all().filter(|id| tree.node(*id).role == Role::Target && tree.node(*id).kind == Kind::Name && tree.name(*id) == n.as_str()).last().unwrap_or(0);
        let given = |id: NodeId| id > set && tree.node(id).kind == Kind::Name && tree.node(id).role == Role::Arg && tree.name(id) == n.as_str() && !tree.node(text.parents[id as usize]).is(flag::MACRO);
        base.all().any(given) && project.type_of(text, &inner[0], n).is_none_or(|t| !t.starts_with('&') && !simple(&t))
    };
    if let Some(n) = runs.iter().zip(&inner).zip(&bounds).find_map(|((r, f), b)| (lang == Lang::CSharp && !r.whole).then(|| unproven(project, r, f, b))?) {
        return Err(format!("`{n}` may be null, and who looked at it before stays outside"));
    }
    // `sock, _ := daemon(t)` where another place keeps both.
    if !base.whole && lang == Lang::Go && outputs.iter().any(|o| o == "_") {
        return Err("one place throws away what another one reads".into());
    }
    if let Some(n) = outputs.iter().find(taken).filter(|_| !base.whole && lang == Lang::Rust) {
        return Err(format!("it gives `{n}` to another"));
    }
    if !base.whole && lang == Lang::Go && base.all().any(loose) {
        return Err("a constant without a type would have one".into());
    }
    // `const at = match.index`, then given back: the place has it already.
    let as_given = |id: &NodeId| {
        let value = tree.child(*id, Role::Value).filter(|_| matches!(tree.node(*id).kind, Kind::Let | Kind::Assign) && tree.node(*id).op == Op::None)?;
        let given = holes.iter().any(|h| h.places.contains(&value)) || tree.node(value).kind == Kind::Name && inputs.iter().any(|i| i == tree.name(value));
        let name = tree.child(*id, Role::Target).map(|t| tree.name(t)).filter(|n| given && outputs.iter().any(|o| o == n))?;
        (base.all().filter(|k| tree.node(*k).role == Role::Target && tree.name(*k) == name).count() == 1).then_some(name)
    };
    if let Some(n) = base.nodes.iter().find_map(as_given).filter(|_| !base.whole) {
        return Err(format!("it would give `{n}` back as it is given"));
    }
    if inputs.len() + holes.len() > INPUTS.max(if base.whole { 8 } else { 0 }) {
        return Err(format!("it needs {} value{}", inputs.len() + holes.len(), if inputs.len() + holes.len() == 1 { "" } else { "s" }));
    }

    // `Kinds.normalize(x)`, `Types.normalize(x)`: a class is no value there.
    if matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Go | Lang::Rust | Lang::C | Lang::Cpp | Lang::Php) {
        let class = |v: &String| v.starts_with(char::is_uppercase) && project.class(v).is_some() && !bounds.iter().any(|b| b.contains(v.as_str()));
        if let Some(v) = holes.iter().flat_map(|h| &h.values).find(|v| class(v)) {
            return Err(format!("`{v}` is a class, not a value"));
        }
    }

    // Values whose name is that of one place, and the names somebody gave them.
    let renamed: std::collections::BTreeMap<String, String> = project.chosen.borrow().as_ref().map(|h| h.values.clone()).unwrap_or_default();
    let shown = |n: &str| renamed.get(n).cloned().unwrap_or_else(|| n.to_owned());
    let apart = |n: &String| (1..runs.len()).any(|i| called[i - 1].get(n).is_some_and(|theirs| theirs != n)) || matches!(lang, Lang::C | Lang::Cpp) && n.starts_with("g_");
    let mut asked: Vec<String> = inputs.iter().filter(|n| apart(n)).cloned().collect();
    asked.extend(holes.iter().filter(|h| !gone.iter().any(|g| source[g.0..g.1].contains(h.name.as_str()))).map(|h| h.name.clone()));
    // What the part calls its own, and each copy otherwise.
    let locals: Vec<String> = {
        let set = |n: &NodeId| tree.node(*n).role == Role::Target && matches!(tree.node(text.parents[*n as usize]).kind, Kind::Let | Kind::Assign);
        let mut all: Vec<String> = Vec::new();
        for n in base.all().filter(set).flat_map(|n| crate::view::names(text, n)).map(|n| tree.name(n).to_owned()) {
            if n != "_" && !inputs.contains(&n) && !bare.contains(&n) && !holes.iter().any(|h| h.name == n) && !all.contains(&n) { all.push(n); }
        }
        // `if (box is { } shipping)`, where another copy says `bank`.
        let mut bound: Vec<&String> = bounds[0].iter().filter(|n| apart(n) && !inputs.contains(n) && !bare.contains(n) && !holes.iter().any(|h| h.name == **n) && !all.contains(n)).collect();
        bound.retain(|n| base.all().any(|id| tree.node(id).kind == Kind::Name && tree.name(id) == **n));
        bound.sort_unstable();
        all.extend(bound.into_iter().cloned());
        all
    };
    asked.extend(locals.iter().filter(|n| apart(n) && replaced.as_ref() != Some(*n)).cloned());
    // Types, where they must be written.
    let says_types = lang == Lang::Php && runs.iter().zip(&inner).any(|(r, f)| hints::typed(r.text, f[f.len() - 1]));
    let mut params = Vec::new();
    // Rust: how each value is lent.
    let mut lent = vec![""; inputs.len()];
    for (k, n) in inputs.iter().enumerate() {
        params.push(if facts.typed || lang == Lang::Php {
            let ty = |i: usize| {
                let own = if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                project.type_of(runs[i].text, &inner[i], &own)
            };
            let mut first = ty(0);
            // Read as an object from the start: it is one there.
            if !base.whole && matches!(lang, Lang::CSharp | Lang::Kotlin | Lang::TypeScript) && (0..runs.len()).all(|i| ty(i).is_none_or(|t| plainly(&t) == plainly(first.as_deref().unwrap_or("")))) && held(base, n) {
                first = first.map(|t| plainly(&t).to_owned());
            }
            if lang == Lang::TypeScript {
                // One of them may be given nothing: what they do is the same, so all can.
                let wide = (0..runs.len()).filter_map(ty).find(|t| t.ends_with(MAYBE));
                let bare = |t: Option<String>| t.map(|t| t.trim_end_matches(MAYBE).to_owned());
                if wide.is_some() && (0..runs.len()).all(|i| bare(ty(i)) == bare(wide.clone())) {
                    first = wide;
                } else if (1..runs.len()).any(|i| ty(i) != first) {
                    return Err(format!("`{n}` has two types"));
                }
            } else if (1..runs.len()).any(|i| ty(i) != first && !(held(base, n) && !base.whole && lang != Lang::Rust && ty(i).as_deref().map(plainly) == first.as_deref())) {
                // One place says it and another does not: nobody knows that they agree.
                let mut said: HashSet<String> = (0..runs.len()).filter_map(ty).collect();
                // A type given for the place that does not say it is one of them too.
                if lang != Lang::Rust {
                    if let Some(t) = told(project, n) {
                        said.insert(t);
                    }
                }
                if said.len() > 1 {
                    return Err(format!("`{n}` has two types"));
                }
                // `proj` here, `a: &M4` there: one of them would have to change.
                if lang == Lang::Rust && !base.whole && said.iter().any(|t| t.starts_with('&')) {
                    return Err(format!("`{n}` is a reference in one place, and the other does not say so"));
                }
                first = None;
            }
            if lang == Lang::TypeScript && !base.whole && !outputs.contains(n) {
                let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                if (0..runs.len()).any(|i| assures(&runs[i], inner[i][0], &own(i))) {
                    return Err(format!("what follows would no longer know that `{n}` is there"));
                }
            }
            // `let key: string | null`, given where it was found not to be: only the code around knows.
            if lang == Lang::TypeScript && first.as_deref().is_some_and(nullable) && !tested(base, n) {
                let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                let bare = |i: usize| ty(i).as_deref().is_some_and(nullable) && !looked_at(&runs[i], inner[i][0], &own(i));
                if !(0..runs.len()).any(bare) {
                    let sure = |i: usize| ty(i).is_some_and(|t| !nullable(&t)) || narrowed(&runs[i], inner[i][0], &own(i));
                    first = first.filter(|_| (0..runs.len()).all(sure)).map(|t| never_null(&t));
                }
            }
            // The body of `|bit| { data.push(bit) }` is all of it, and `data` is not its own.
            let whole = base.whole && receives(tree, inner[0][0], n);
            if lang == Lang::Swift && !whole {
                let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                if n.starts_with('$') || (0..runs.len()).any(|i| swift::copied(&runs[i], &inner[i], &own(i))) {
                    return Err(format!("it changes `{n}`, or a copy of it"));
                }
            }
            // A `struct` is given as a copy: what its methods change is lost.
            if let Some(t) = first.as_ref().filter(|_| lang == Lang::CSharp && !whole) {
                let is_struct = |ty: &str| project.class(ty).is_some_and(|(u, c)| {
                    project.text(&u.path).as_ref().as_ref().is_some_and(|t| words(slice(t, c.node).split('{').next().unwrap_or("")).any(|w| w == "struct"))
                });
                let used = base.all().any(|id| tree.node(id).kind == Kind::Member && tree.child(id, Role::Object).is_some_and(|o| tree.name(o) == n) && tree.node(id).role == Role::Callee);
                if used && words(t).last().is_some_and(|w| is_struct(w) || matches!(w, "Utf8JsonReader" | "HashCode" | "SequenceReader" | "SpinWait" | "Enumerator")) {
                    return Err(format!("a copy of `{n}` would change, not `{n}`"));
                }
            }
            let known = first.is_some();
            // What the code says of it at its own place is not what was given.
            // Another place says its own type, not this one's.
            if let Some(t) = told(project, n).filter(|_| facts.typed) {
                if let Some(theirs) = ty(0).filter(|k| !alike(lang, k, &t)) {
                    return Err(format!("`{n}` is a `{theirs}` in the code, not a `{t}`"));
                }
            }
            // `auto win = …` says nothing to who writes a parameter.
            if lang == Lang::Cpp && first.as_ref().is_some_and(|t| words(t).any(|w| w == "auto")) {
                return Err(format!("the type of `{n}` is not written"));
            }
            if first.is_none() && lang == Lang::TypeScript && told(project, n).is_none() && crate::odd::key(base, n) {
                return Err(format!("the type of `{n}` is one of what it is looked up in"));
            }
            let first = first.or_else(|| (facts.typed || says_types).then(|| ask(project, n)));
            // `int pipes[8][2]`: its type goes around its name.
            if !known && matches!(lang, Lang::C | Lang::Cpp) && table(source, n) {
                return Err(format!("`{n}` is an array of arrays"));
            }
            match first {
                Some(_) if !known && !whole && matches!(lang, Lang::Rust | Lang::Swift | Lang::Kotlin) && sets(base, n) => return Err(format!("it changes `{n}`")),
                // A struct of Go is given as a copy: what is written there would be lost.
                Some(_) if !known && !whole && lang == Lang::Go && changed(base, n) => return Err(format!("it changes `{n}`, that may be a copy")),
                // Changed through a `mut` of its own in one place and not in the other: no type fits both.
                Some(_) if !known && !whole && lang == Lang::Rust && {
                    let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                    let bare = |i: usize| changeable(runs[i].text, &inner[i], &own(i));
                    (1..runs.len()).any(|i| bare(i) != bare(0))
                } => return Err(format!("`{n}` is lent in one place and not in another")),
                // Rust: a `mut` value is lent, or goes with what is done, whatever its type is.
                Some(t) if !known && !whole && lang == Lang::Rust && told(project, n).is_none() && changeable(text, &inner[0], n) => {
                    if only_seen(project, base, n, None) {
                        lent[k] = if only_read(base, n) { "&" } else { "&mut " };
                        declared(facts, &shown(n), &format!("{}{t}", lent[k]))
                    } else if (0..runs.len()).all(|i| ends_there(&runs[i], &inner[i], if i == 0 { n } else { called[i - 1].get(n).unwrap_or(n) })) {
                        declared(facts, &format!("{}{}", if touched(base, base.all(), n) { "mut " } else { "" }, shown(n)), &t)
                    } else {
                        return Err(format!("it takes `{n}` away"));
                    }
                }
                // Given back as it is: what is only lent cannot be.
                Some(_) if !known && !whole && lang == Lang::Rust && changeable(text, &inner[0], n) && !only_seen(project, base, n, None) && told(project, n).is_some_and(|t| t.starts_with('&')) => {
                    return Err(format!("it keeps `{n}`: give its own type, not a reference"));
                }
                // Nothing can be said of a type nobody knows: what is given is looked at again.
                Some(t) if !known && told(project, n).is_none() => declared(facts, &variable(lang, &shown(n)), &t),
                // Tested above, it is no longer null there: a parameter forgets it.
                Some(t) if !whole && lang == Lang::Kotlin && t.ends_with('?') => return Err(format!("`{n}` may be known not to be null there")),
                // Copied, it would be another object; some cannot be.
                Some(t) if lang == Lang::Cpp && (!whole && !plain(&t) || shared.contains(n)) => {
                    outputs.retain(|o| o != n);
                    wanted.iter_mut().for_each(|w| w.retain(|o| o != n));
                    declared(facts, &shown(n), &format!("{} &", t.trim_end_matches(['&', ' '])))
                }
                Some(t) if !whole && facts.typed && changed(base, n) && !held_once(project, lang, &t) && !(lang == Lang::CSharp && told(project, n).is_some()) => {
                    return Err(format!("it changes `{n}`"));
                }
                Some(t) if !whole && matches!(lang, Lang::Go | Lang::C | Lang::Cpp) && pointed(text, inner[0][inner[0].len() - 1], n, &t) => {
                    return Err(format!("something else holds `{n}`: a copy would not follow"));
                }
                Some(t) if !whole && lang == Lang::Rust && !t.starts_with('&') && !simple(&t) => {
                    let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                    let changes: Vec<bool> = (0..runs.len()).map(|i| changeable(runs[i].text, &inner[i], &own(i))).collect();
                    // What nobody reads after it can go with it.
                    let last = |i: usize| ends_there(&runs[i], &inner[i], &own(i));
                    let alike = changes.iter().all(|c| *c == changes[0]);
                    let seen: Vec<bool> = (0..runs.len()).map(|i| only_seen(project, &runs[i], &own(i), Some(&t))).collect();
                    let taken = seen.iter().any(|s| !s) || (0..runs.len()).any(|i| emptied(project, &runs[i], &own(i), &t));
                    if alike && taken && (0..runs.len()).all(last) {
                        params.push(declared(facts, &format!("{}{}", if changes[0] && touched(base, base.all(), n) { "mut " } else { "" }, shown(n)), &t));
                        continue;
                    }
                    if taken || !alike {
                        return Err(format!("it takes `{n}` away"));
                    }
                    let looked = only_read(base, n);
                    lent[k] = if changes[0] && !looked { "&mut " } else { "&" };
                    // `&Vec<T>` says no more than `&[T]`, and takes less.
                    let slice = t.strip_prefix("Vec<").and_then(|t| t.strip_suffix('>')).filter(|_| looked).map(|t| format!("[{t}]")).or_else(|| (looked && t == "String").then(|| "str".into()));
                    declared(facts, &shown(n), &format!("{}{}", lent[k], slice.unwrap_or(t)))
                }
                Some(t) if lang == Lang::Swift && {
                    let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                    let given: Vec<_> = runs.iter().enumerate().map(|(i, r)| (r.text, &inner[i][..], own(i))).collect();
                    swift::kept(project, &given, &t)
                } => declared(facts, &shown(n), &format!("@escaping {t}")),
                Some(t) => {
                    // Whoever names the type of what is lent may not see that the value is not lent yet.
                    if !known && lang == Lang::Rust && t.starts_with('&') && !t.starts_with("&mut") {
                        // `let row = &rows[0];` is lent as it is.
                        let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                        let ready = |i: usize| {
                            let (tree, f) = (&runs[i].text.tree, inner[i][inner[i].len() - 1]);
                            tree.subtree(f).any(|l| tree.node(l).kind == Kind::Let && tree.child(l, Role::Target).is_some_and(|t| tree.name(t) == own(i)) && tree.child(l, Role::Value).is_some_and(|v| tree.node(v).op == Op::Ref))
                        };
                        let ready: Vec<bool> = (0..runs.len()).map(ready).collect();
                        if ready.iter().any(|r| *r != ready[0]) {
                            return Err(format!("`{n}` is lent in one place and not in another"));
                        }
                        if !ready[0] { lent[k] = "&"; }
                    }
                    if !known && lang == Lang::Rust && t.starts_with("&mut") {
                        let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                        let bare: Vec<bool> = (0..runs.len()).map(|i| changeable(runs[i].text, &inner[i], &own(i))).collect();
                        if bare.iter().any(|b| *b != bare[0]) {
                            return Err(format!("`{n}` is lent in one place and not in another"));
                        }
                        if bare[0] { lent[k] = "&mut "; }
                    }
                    // A whole function lends a parameter the same way a part of one does.
                    let lent_whole = whole && lang == Lang::Rust && !t.starts_with('&') && !simple(&t) && {
                        let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
                        let changes: Vec<bool> = (0..runs.len()).map(|i| changeable(runs[i].text, &inner[i], &own(i))).collect();
                        let seen: Vec<bool> = (0..runs.len()).map(|i| only_seen(project, &runs[i], &own(i), Some(&t))).collect();
                        changes.iter().all(|c| *c == changes[0]) && seen.iter().all(|s| *s) && !(0..runs.len()).any(|i| emptied(project, &runs[i], &own(i), &t)) && {
                            let looked = only_read(base, n);
                            lent[k] = if changes[0] && !looked { "&mut " } else { "&" };
                            true
                        }
                    };
                    if lent_whole {
                        let looked = only_read(base, n);
                        let slice = t.strip_prefix("Vec<").and_then(|t| t.strip_suffix('>')).filter(|_| looked).map(|t| format!("[{t}]")).or_else(|| (looked && t == "String").then(|| "str".into()));
                        declared(facts, &shown(n), &format!("{}{}", lent[k], slice.unwrap_or(t)))
                    } else {
                        let written = || tree.with_role(inner[0][0], Role::Param).any(|p| tree.name(p) == *n && slice(text, p).starts_with("mut "));
                        let again = if lang == Lang::Rust && if whole { written() } else { sets(base, n) } { "mut " } else { "" };
                        declared(facts, &format!("{again}{}", variable(lang, &shown(n))), &t)
                    }
                }
                None => variable(lang, &shown(n)),
            }
        } else {
            variable(lang, &shown(n))
        });
    }
    let ours: Vec<String> = holes.iter().map(|h| h.name.clone()).collect();
    for hole in &mut holes {
        if lang == Lang::Swift && hole.places.iter().any(|p| swift::filled(text, *p)) {
            return Err(format!("it changes `{}`, or a copy of it", hole.name));
        }
        if facts.typed && hole.ty.is_none() {
            // `true` may be of a type that is written like a `Bool`.
            if lang == Lang::Swift && hole.places.iter().any(|p| tree.node(*p).kind == Kind::Literal) {
                return Err(crate::holes::UNKNOWN.into());
            }
            if crate::types::unlike(project, lang, &hole.values) {
                return Err("what differs is of two types".into());
            }
            hole.ty = Some(ask(project, &hole.name));
        }
        if says_types && hole.ty.is_none() {
            hole.ty = Some(hints::literal(&hole.values).map_or_else(|| ask(project, &hole.name), |t| if t == "str" { "string".into() } else { t.into() }));
        }
        if let Some((t, known)) = told(project, &hole.name).zip(hole.ty.as_ref()).filter(|(t, known)| facts.typed && !alike(lang, known, t)) {
            return Err(format!("`{}` is a `{known}` in the code, not a `{t}`", hole.name));
        }
        hole.name = shown(&hole.name);
        params.push(match &hole.ty {
            Some(ty) if says_types => declared(facts, &hole.reference(facts), ty),
            _ => hole.written(facts)?,
        });
    }
    if matches!(lang, Lang::C | Lang::Cpp) {
        for (p, n) in params.iter_mut().zip(inputs.iter().chain(&ours)) {
            *p = dress::stars(source, p, &shown(n));
        }
    }
    let labels: Vec<String> = if lang != Lang::Swift { Vec::new() } else {
        params.iter_mut().enumerate().map(|(k, p)| match p.strip_prefix("_ ").filter(|_| k > 0).map(str::to_owned) {
            Some(rest) => { *p = rest; format!("{}: ", p.split(':').next().unwrap_or("")) }
            None => String::new(),
        }).collect()
    };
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
        // `CJSON_PUBLIC(cJSON *)`: the macro says who sees the function.
        ty(0).map(|t| match t.split_once('(').filter(|(m, _)| matches!(lang, Lang::C | Lang::Cpp) && shouted(m)) {
            Some((_, rest)) => rest.trim_end().trim_end_matches(')').trim().to_owned(),
            None => t,
        })
    } else {
        let types: Vec<Option<String>> = outputs.iter().map(|n| project.type_of(text, &inner[0], n)).collect();
        // `auto names = [&](…) { … };`: its type has no name.
        let closure = |n: &NodeId| tree.node(*n).kind == Kind::Let && tree.child(*n, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Function) && tree.with_role(*n, Role::Target).any(|t| outputs.iter().any(|o| o == tree.name(t)));
        if matches!(lang, Lang::Cpp | Lang::Rust) && base.all().any(|n| closure(&n)) {
            return Err("what it gives is a function written there: its type has no name".into());
        }
        let needed = facts.typed && lang != Lang::TypeScript;
        let unknown = needed && types.iter().any(Option::is_none);
        // As the file does for most of its functions.
        let says = lang == Lang::TypeScript && {
            let named: Vec<NodeId> = tree.functions().filter(|f| !tree.name(*f).is_empty() && !tree.node(*f).is(flag::LAMBDA)).collect();
            named.iter().filter(|f| tree.child(**f, Role::Type).is_some()).count() * 2 > named.len()
        };
        let waits = base.all().any(|n| tree.node(n).op == Op::Await && outside_function(base, n));
        match (needed, types.len()) {
            _ if unknown => Some(ask(project, crate::GIVES)),
            (_, 0) if says_types => Some(if early.is_some() { "bool" } else { "void" }.into()),
            (_, 1) if says_types => {
                let ty = types.into_iter().next().flatten().unwrap_or_else(|| ask(project, crate::GIVES));
                Some(if early.is_some() && !ty.starts_with(['?', 'T']) && !ty.contains('|') { format!("?{ty}") } else { ty })
            }
            _ if says_types => Some("array".into()),
            (false, 0) if says => {
                let ty = if early.is_some() { "boolean" } else { "void" };
                Some(if waits { format!(": Promise<{ty}>") } else { format!(": {ty}") })
            }
            (false, 1) if says && !waits && !across && early.is_none() => types.into_iter().next().flatten().map(|t| format!(": {t}")),
            (false, _) | (_, 0) => None,
            // `const std::string &name = row.name();`: what the call gives is gone when the function ends.
            (_, 1) if lang == Lang::Cpp => types.into_iter().next().flatten().map(|t| match t.trim_end().strip_suffix('&').map(str::trim_end).and_then(|t| t.strip_prefix("const ")) {
                Some(bare) => bare.to_owned(),
                None => t,
            }),
            (_, 1) => types.into_iter().next().flatten(),
            _ if lang == Lang::CSharp && types.iter().flatten().any(|t| t.contains('*')) => return Err("a pointer cannot be one of several values".into()),
            _ => Some(format!("({})", types.into_iter().flatten().collect::<Vec<_>>().join(", "))),
        }
    };
    // `async def f(): return make(1)` waits for nothing: what it shares is given at once.
    let idle = matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) && { let (start, end) = base.span(); !words(&source[start..end]).any(|w| matches!(w, "await" | "async")) };
    if script && waits && !base.whole && outputs.len() == 1 {
        let own = |i: usize| if i == 0 { outputs[0].clone() } else { called[i - 1].get(&outputs[0]).cloned().unwrap_or(outputs[0].clone()) };
        if (0..runs.len()).any(|i| pending(&runs[i], inner[i][0], &own(i))) {
            return Err(format!("`{}` may be a promise: given by a function that waits, it is waited for", outputs[0]));
        }
    }
    let whole_async = base.whole && !idle && tree.node(owner).is(flag::ASYNC);
    let asynchronous = waits || whole_async;
    let throwing = lang == Lang::Swift && runs.iter().zip(&inner).any(|(r, f)| swift::throws(r, f[0]));
    if asynchronous && !script && !matches!(lang, Lang::Python | Lang::Swift) && !base.whole {
        return Err("it waits".into());
    }

    if local(&params.join(" ")) || result.as_deref().is_some_and(local) {
        return Err("it uses a type of the function around it".into());
    }
    // Out of its type, what is done names `CodingKeys` no more than its head does.
    let named: Vec<String> = if lang == Lang::Swift && class.is_none() { base.all().filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n).to_owned()).collect() } else { Vec::new() };
    if lang == Lang::Swift && result.as_deref().is_some_and(swift::lent) {
        return Err("what it gives lives no longer than what it is made from".into());
    }
    if lang == Lang::Swift && swift::hidden(project, text, class, params.iter().chain(&result).chain(&named)) {
        return Err("it needs a type that is declared in another one".into());
    }
    let own = class.map_or("", |c| tree.name(c));
    if lang == Lang::Swift && params.iter().filter_map(|p| p.split_once(": ").map(|p| p.1)).chain(result.as_deref()).any(|t| swift::vague(project, own, t)) {
        return Err("one of its types is not written in full".into());
    }
    // `UseCase<_, ()>`: the compiler guesses it in a function, not in a head. `Chars<'_>` is in full.
    if lang == Lang::Rust && params.iter().chain(&result).map(|t| t.replace("'_", "")).any(|t| words(&t).any(|w| w == "_")) {
        return Err("one of its types is not written in full".into());
    }
    // `'a` belongs to the function that declares it.
    if lang == Lang::Rust && params.iter().chain(&result).map(|t| t.replace("'_", "")).any(|t| t.replace("'static", "").contains('\'')) {
        return Err("it borrows for as long as the function around it says".into());
    }
    if crate::outside::of_c(text) && params.iter().any(|p| p.contains('&')) {
        return Err("its file may be read as C, that has no references".into());
    }
    // An object of C++ made there may be one that is never copied.
    if lang == Lang::Cpp && !returns {
        let kept = |t: &str| plain(t) || t.starts_with(UNKNOWN) || words(t).any(|w| w == "std") || t == "string";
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
        if lang == Lang::Go {
            let at = base.span().0;
            let ty = project.type_of(text, &inner[0], n).unwrap_or_else(|| ask(project, n));
            declares.push((at, at, format!("var {n} {ty}\n{}", indent(source, at))));
            continue;
        }
        if !(script || matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java)) {
            return Err(format!("it sets `{n}`, declared outside of it"));
        }
        let word = if script { "let ".into() } else {
            format!("{} ", project.type_of(text, &inner[0], n).unwrap_or_else(|| ask(project, n)))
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
    let gives: Vec<Vec<String>> = outputs.iter().map(|n| {
        (0..runs.len()).map(|i| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) }).collect()
    }).collect();
    let holders: Vec<String> = runs.iter().zip(&inner).map(|(r, f)| f.iter().map(|f| r.text.name(*f)).find(|n| !n.is_empty()).unwrap_or_default()).collect();
    let holders: Vec<&str> = holders.iter().map(String::as_str).collect();
    let about = About { runs, holders: &holders, inputs: &inputs, gives: &gives, returns, differs: holes.len() };
    let (name, open) = helper(project, &about, title, host, across)?;
    // `[go, count]`: two things that have nothing to do with each other.
    let loose = outputs.len() > 1 && gives.iter().any(|g| g.iter().any(|n| crate::name::loose(n)));
    // Two tests of the same: one goes, or was meant to check something else.
    let twice = base.whole && holes.is_empty() && runs.iter().all(|r| r.whole && sci_dup::is_test(&r.text.path));
    let cut = runs.iter().any(|r| {
        // `SKIP(p);` three times, and only the first taken.
        let last = slice(r.text, r.nodes[r.nodes.len() - 1]);
        let end = r.text.tree.node(r.nodes[r.nodes.len() - 1]).end as usize;
        r.nodes.len() > 1 && r.text.source[end..].trim_start_matches([';', ' ', '\n', '\r', '\t']).starts_with(last)
    });
    // `right` given for what another calls `left`: the lines would say one and do the other.
    let turned = inputs.iter().find(|n| called.iter().filter_map(|c| c.get(*n)).any(|o| opposed(n, o)));
    // Two functions that would only call the third.
    let named = |r: &Run, f: &[NodeId]| !r.text.tree.name(f[0]).is_empty() && !r.text.tree.node(f[0]).is(flag::LAMBDA);
    let hollow = holes.is_empty() && !twice && (across || base.nodes.len() > 1) && runs.iter().zip(&inner).all(|(r, f)| r.whole && named(r, f));
    let many = (!base.whole || at_once(base, inner[0][0]).is_some()) && inputs.len() + holes.len() >= INPUTS;
    let doubt = if many {
        Some(format!("it would take {} values one after the other", inputs.len() + holes.len()))
    } else if let Some(n) = turned {
        Some(format!("`{n}` is given for its opposite too: the names in it would mislead"))
    } else if cut {
        Some("the last of these lines comes again right after them".into())
    } else if let Some(why) = runs.iter().zip(&inner).find_map(|(r, f)| crate::odd::half(r, f[f.len() - 1])) {
        Some(why)
    } else if runs.iter().any(|r| crate::odd::listed(r, host)) {
        Some("a hook lists what it reads, and the new function would be part of it".into())
    } else if crate::odd::asserts(base) {
        Some("it only checks: what fails would no longer say where".into())
    } else if twice {
        Some("these tests do exactly the same: one is enough, or one was meant to differ".into())
    } else if hollow {
        Some(format!("{HOLLOW}: one of them is enough"))
    } else if outputs.len() > 1 && wanted.iter().any(|w| w.len() < outputs.len()) {
        Some("it gives several values, and one of the places does not read them all".into())
    } else if let Some(n) = outputs.iter().find(|n| outputs.len() == 1 && base.nodes.len() > 1 && inputs.contains(n) && crate::odd::passed(base, n)) {
        Some(format!("it takes `{n}` only to give it back"))
    } else if let Some(n) = outputs.iter().find(|n| crate::odd::turning(base, n)) {
        Some(format!("it gives `{n}`, that a loop leaves at its last turn"))
    } else if loose {
        Some("it gives several values that have no common name".into())
    } else if crate::jvm::broad(&throws) && !runs.iter().zip(&inner).any(|(r, f)| crate::jvm::broad(crate::jvm::declared(r.text, f[0]))) {
        // Its code may throw nothing: `catch (Exception e)` is no proof.
        Some("it would say that it throws anything, only because each place catches everything".into())
    } else if let Some(why) = outputs.first().filter(|_| outputs.len() == 1).and_then(|n| unrelated(base, n, &inputs)) {
        Some(why)
    } else if let Some(c) = crate::odd::apart(base, &runs[1..].iter().collect::<Vec<_>>()) {
        Some(format!("the comment `{c}` is about one of the places"))
    } else if let Some(c) = dress::about_one(base, holes.iter().flat_map(|h| h.places.iter().copied()), &runs[1..].iter().collect::<Vec<_>>()) {
        Some(format!("the comment `{c}` is about one of the places"))
    } else if let Some((near, f)) = dress::nearly(runs, &holes.iter().map(|h| h.values[0].clone()).collect::<Vec<_>>()) {
        let line = near.source[..near.tree.node(f).start as usize].matches('\n').count() + 1;
        Some(format!("{}, line {line}, {}", near.tree.name(f), dress::NEARLY))
    } else {
        stranger.or_else(|| holes.iter().find(|h| h.vague && !renamed.contains_key(&h.name)).map(|h| format!("no name in the code says what `{}` is", sci_uast::cut(&h.values[0], 41))))
    };
    // What the file says of its types, in Python.
    let mut untyped = None;
    let hinted = lang == Lang::Python && runs.iter().zip(&inner).any(|(r, f)| f.iter().any(|f| hints::typed(r.text, *f)));
    let mut spoken: HashSet<String> = HashSet::new();
    let mut result = result;
    // A checker reads `main` too, though it says no type itself.
    if hinted || lang == Lang::Python && (0..tree.nodes.len() as NodeId).any(|f| tree.node(f).kind == Kind::Function && hints::typed(text, f)) {
        for (i, r) in runs.iter().enumerate().filter(|(_, r)| !r.whole) {
            let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
            if let Some(n) = inputs.iter().map(own).find(|n| first_filled(r, inner[i][0], n)) {
                return Err(format!("`{n}` is empty before it, and only what is put there says its type"));
            }
        }
    }
    if hinted {
        let known = |ty: Option<String>| ty.filter(|t| hints::writable(text, t));
        for (k, n) in inputs.iter().enumerate() {
            let own = |i: usize| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
            let each: Vec<Option<String>> = (0..runs.len()).map(|i| {
                let ty = hints::variable(project, runs[i].text, &inner[i], &own(i))?;
                let maybe = ty.contains("None") || ty.starts_with("Optional[");
                if !maybe || tested(base, n) || !looked_at(&runs[i], inner[i][0], &own(i)) { return Some(ty); }
                // `if match is None: return` above: it is there.
                let bare = ty.strip_suffix(" | None").or_else(|| ty.strip_prefix("Optional[").and_then(|t| t.strip_suffix(']')))?;
                narrowed(&runs[i], inner[i][0], &own(i)).then(|| bare.to_owned())
            }).collect();
            // One place says it and another does not: nobody knows that they agree.
            let mut all: Vec<String> = if each.contains(&None) { Vec::new() } else { each.into_iter().flatten().collect() };
            all.dedup();
            if let Some(ty) = known(all.pop().filter(|_| all.is_empty())).or_else(|| Some(ask(project, n))) {
                params[k] = format!("{}: {ty}", shown(n));
                spoken.extend(words(&ty).map(str::to_owned));
            }
        }
        for (k, h) in holes.iter().enumerate() {
            if let Some(ty) = hints::literal(&h.values).map(str::to_owned).or_else(|| Some(ask(project, &ours[k]))) {
                params[inputs.len() + k] = format!("{}: {ty}", h.name);
            }
        }
        if let Some(p) = params.iter().find(|p| !p.contains(": ")) {
            untyped = Some(format!("no type is known for `{p}`, and its neighbours have theirs"));
        }
        // `Any` is what a review asks to replace.
        if let Some((n, _)) = params.iter().filter_map(|p| p.split_once(": ")).find(|(_, ty)| *ty == hints::ANY) {
            untyped = Some(format!("the type of `{n}` is not known, and its neighbours have theirs"));
        }
        if !returns {
            let types: Option<Vec<String>> = outputs.iter().map(|n| known(hints::variable(project, text, &inner[0], n))).collect();
            let types = if types.is_none() { Some(vec![ask(project, crate::GIVES)]) } else { types };
            result = match types.as_deref() {
                Some([]) if early.is_some() => Some("bool".into()),
                Some([]) => Some("None".into()),
                // As the file writes it.
                Some([one]) if early.is_some() && one.contains("None") => Some(one.clone()),
                Some([one]) if early.is_some() => if source.contains(" | None") { Some(format!("{one} | None")) } else if source.contains("Optional[") { Some(format!("Optional[{one}]")) } else { None },
                // `(A, B)`, as other languages write it.
                Some([one]) => Some(one.strip_prefix('(').and_then(|t| t.strip_suffix(')')).map_or(one.clone(), |t| format!("tuple[{t}]"))),
                Some(all) => Some(format!("tuple[{}]", all.join(", "))),
                None => None,
            };
        }
        if !returns && untyped.is_none() && told(project, crate::GIVES).is_none() && result.as_deref().is_some_and(vague) {
            untyped = Some("the type of what it gives is not known, and its neighbours have theirs".into());
        }
        spoken.extend(result.iter().flat_map(|t| words(t)).map(str::to_owned));
        // Python reads them as it defines the function: a class around it is not there yet.
        let late = |ty: &str| !ty.contains(['"', '\'']) && words(ty).any(|w| later(text, base.nodes[0], w));
        if !source.contains("from __future__ import annotations") {
            for p in &mut params {
                if let Some((n, ty)) = p.split_once(": ").filter(|p| late(p.1)) {
                    *p = format!("{n}: \"{ty}\"");
                }
            }
            result = result.map(|t| if late(&t) { format!("\"{t}\"") } else { t });
        }
    }
    let home = if across && place::shares(lang) && !settled {
        let mut texts: Vec<&Text> = Vec::new();
        for r in runs {
            if !texts.iter().any(|t| t.path == r.text.path) { texts.push(r.text); }
        }
        let mut needs = free(text, &base.nodes, &bounds[0]);
        needs.retain(|n| !sakes.contains(n) && !holes.iter().any(|h| h.values[0] == *n));
        needs.extend(spoken.into_iter().filter(|w| !w.starts_with(UNKNOWN)));
        if lang == Lang::TypeScript {
            // `services: ServiceContainer`: only the types, not the names before them.
            let types = params.iter().filter_map(|p| p.split_once(": ")).map(|p| p.1).chain(result.as_deref());
            needs.extend(types.flat_map(words).filter(|w| w.starts_with(char::is_uppercase) && project.meaning(&text.path, w) != crate::project::Meaning::Outside).map(str::to_owned));
        }
        let (from, to) = base.span();
        let home = place::choose(project, &texts, text, &needs, &source[from..to], &name)?;
        if let Some(i) = runs.iter().position(|r| r.text.path == home.path).filter(|i| *i > 0) {
            let mut turned = runs.to_vec();
            turned.rotate_left(i);
            return if turned[0].text.path == text.path { Err("the files would import each other".into()) } else { written(project, &turned, title, true) };
        }
        project.stands(lang, &source[base.span().0..base.span().1], &text.path, &home.path)?;
        Some(home).filter(|h| h.path != text.path)
    } else {
        None
    };
    let at = if home.is_some() { 0 } else {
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
            // `YAML_DECLARE(int)` is the type of the function below it.
            let declares = |l: &str| l.trim_end().ends_with(')') && l.split('(').next().is_some_and(|w| w.len() > 2 && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
            if at > 0 && declares(&source[line_start(source, at - 1)..at]) {
                at = above(source, line_start(source, at - 1));
            }
            // `template <typename T>` and an attribute line belong to the function below them.
            loop {
                if at == 0 {
                    break;
                }
                let up = line_start(source, at - 1);
                let line = source[up..at].trim();
                let mut said = words(line);
                // `NAMESPACE_BEGIN` opens what follows: it is not a mark of it.
                let opens = |w: &str| ["BEGIN", "END", "OPEN", "CLOSE", "NAMESPACE", "DECLS"].iter().any(|o| w.contains(o));
                let prefix = line.starts_with("[[") || said.next().is_some_and(|w| shouted(w) && !opens(w)) && said.next().is_none() && !line.ends_with(';') || line.ends_with('>') && line.contains("template");
                if line.is_empty() || !prefix {
                    break;
                }
                at = up;
            }
            // The comment of the function below may stand one empty line above it.
            let before = source[..at].trim_end();
            if before.ends_with("*/") && source[before.len()..at].matches('\n').count() == 2 {
                let banner = |c: &str| ["----", "====", "****", "opyright"].iter().any(|b| c.contains(b));
                if let Some(start) = before.rfind("/*").filter(|i| !banner(&before[*i..])).map(|i| line_start(source, i)).filter(|i| *i > 0) {
                    at = start;
                }
            }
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
    let at = if home.is_some() || conditions(source, at) == conditions(source, base.span().0) { at } else {
        // Among the lines that `#if` keeps or leaves out with the first of them.
        // Above the class, when the function stands outside of it.
        let whole = |f: NodeId| if class.is_some() { f } else { around[0].iter().copied().filter(|n| tree.node(*n).kind == Kind::Class && tree.node(*n).op != Op::Namespace).last().unwrap_or(f) };
        let member = inner[0].last().map_or(at, |f| above(source, line_start(source, tree.node(whole(*f)).start as usize)));
        if conditions(source, member) != conditions(source, base.span().0) {
            return Err("`#if` decides what is built there".into());
        }
        member
    };
    // Ruby: `private` decides for what follows it, so an instance helper goes
    // after it when the class has one, and under a new one at its end else.
    // A `private` of `class << self` decides for its own methods only: the
    // tree splices them into the class, so it is known by what follows it.
    let ruby_put: Option<(usize, u8)> = if lang == Lang::Ruby && home.is_none() && class.is_some() && !ruby_singleton {
        let kids: Vec<NodeId> = tree.children(host).collect();
        let close = class.and_then(|c| {
            let at = line_start(source, tree.node(c).end as usize);
            (source[at..line_end(source, at)].trim() == "end").then_some(at)
        });
        let after = |p: NodeId| kids.iter().copied().find(|c| tree.node(*c).kind == Kind::Function && tree.node(*c).start > tree.node(p).end);
        let mut marked = false;
        let mut put = None;
        for c in &kids {
            if tree.node(*c).kind != Kind::Name {
                continue;
            }
            let word = slice(text, *c).trim();
            if word != "private" && word != "module_function" {
                continue;
            }
            let Some(f) = after(*c) else {
                marked |= word == "private";
                continue;
            };
            // `module_function` methods carry the static mark too, in their own region.
            if word == "private" && tree.node(f).is(flag::STATIC) {
                continue;
            }
            marked = true;
            put = Some((above(source, line_start(source, tree.node(f).start as usize)), 0));
            break;
        }
        match put {
            Some(at) => Some(at),
            None if marked => close.map(|at| (at, 2)),
            None => close.map(|at| (at, 1)),
        }
    } else { None };
    let cfg = |r: &Run, f: NodeId| {
        let n = line_start(&r.text.source, r.text.tree.node(f).start as usize);
        // What `#[target_feature(…)]` or a comment cuts from the other marks is still above it.
        let from = r.text.source[..n].rfind("\n\n").unwrap_or(0).min(above(&r.text.source, n));
        let tree = &r.text.tree;
        let to = tree.child(f, Role::Body).map_or(n, |b| tree.node(b).start as usize);
        r.text.source[from..to.max(n)].contains("#[cfg(")
    };
    let within = |r: &Run| {
        let (from, to) = r.span();
        r.text.source[above(&r.text.source, line_start(&r.text.source, from))..to].contains("#[cfg(")
    };
    if lang == Lang::Rust && (runs.iter().any(within) || runs.iter().zip(&inner).any(|(r, f)| f.iter().any(|f| cfg(r, *f)))) {
        return Err("`cfg` decides what is built there".into());
    }
    let constant = |r: &Run, f: NodeId| slice(r.text, f).split("fn ").next().is_some_and(|h| words(h).last() == Some("const") || h.contains("const unsafe "));
    if lang == Lang::Rust && runs.iter().zip(&inner).any(|(r, f)| constant(r, f[0])) {
        return Err("a constant function calls only others that are".into());
    }
    if home.is_none() && runs.iter().any(|r| !away(r) && conditions(source, r.span().0) != conditions(source, at)) {
        return Err("`#if` does not build them together".into());
    }
    let outer = if home.is_some() { String::new() } else {
        let mut i = at;
        // `#if` stands at the start of its line, whatever is around.
        let mark = |l: &str| l.trim().is_empty() || matches!(lang, Lang::CSharp | Lang::C | Lang::Cpp) && l.trim_start().starts_with('#');
        while i < source.len() && mark(&source[i..line_end(source, i)]) { i = line_end(source, i); }
        indent(source, i).to_owned()
    };
    // The top of the file, in the middle of a method: what is around was not read.
    if host == 0 && !outer.is_empty() && (lang == Lang::Php || !tree.unread.is_empty()) {
        return Err("a part of its file cannot be read".into());
    }
    let (from, to) = base.span();
    // The same words above each of them are about these lines: they go with them.
    let remarks: Vec<_> = runs.iter().map(|r| hints::remark(r, r.span().0).filter(|_| !r.bodied())).collect();
    let common = remarks[0].as_ref().is_some_and(|a| remarks.iter().all(|b| b.as_ref().is_some_and(|b| a.1 == b.1)));
    let inside = indent(source, from).to_owned();
    let unit = step(text, owner).unwrap_or_else(|| unit(source));
    let width = project.width(text);
    let deep = format!("{outer}{unit}");
    let mut code = String::new();
    let short = matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript);
    // Only what someone wrote: a line made here would say nothing.
    let line = remarks[0].as_ref().filter(|_| short && hints::documents(text, !across)).and_then(|r| r.1.lines().next().filter(|l| !l.starts_with('@')).map(str::to_owned));
    let mut last = remarks[0].as_ref().filter(|_| common && line.is_none()).map_or(line_start(source, from), |r| r.0);
    if base.bodied() {
        (code, last) = (inside.clone(), from);
    }
    let holes_of = |h: &crate::holes::Hole| h.places.iter().map(|p| {
        let up = tree.node(text.parents[*p as usize]);
        // `{ reverse: reverse }` is written `{ reverse }`.
        if matches!(lang, Lang::Rust | Lang::JavaScript | Lang::TypeScript) && up.kind == Kind::Entry && source[up.start as usize..tree.node(*p).start as usize].trim_end().strip_suffix(':') == Some(h.name.as_str()) {
            return (up.start as usize, tree.node(*p).end as usize, h.name.clone());
        }
        (tree.node(*p).start as usize, tree.node(*p).end as usize, h.at(text, *p, facts))
    }).collect::<Vec<_>>();
    // What was given another name has it everywhere.
    let mut other: Vec<(usize, usize, String)> = Vec::new();
    for (old, new) in &renamed {
        // A parameter kept under its own name is a parameter.
        let kept = old == new && (inputs.contains(old) || ours.contains(old));
        if !inputs.contains(old) {
            if !ours.contains(old) && !locals.contains(old) { return Err(format!("`{old}` is not a value it receives")); }
            if !kept && gone.iter().any(|g| source[g.0..g.1].contains(old.as_str())) { return Err(format!("`{old}` keeps its name")); }
        }
        let fits = !new.is_empty() && new.chars().all(|c| c.is_alphanumeric() || c == '_') && !new.starts_with(|c: char| c.is_numeric()) && !crate::holes::reserved(tree.lang, new);
        // Another value of the function around does not matter: the new one does not see it.
        let other_hole = holes.iter().zip(&ours).any(|(h, own)| own != old && h.name == *new);
        if fits && (other_hole || renamed.iter().any(|(o, n)| o != old && n == new) || !kept && used(base, new)) {
            return Err(format!("`{old}` cannot be named `{new}`: the code already has a `{new}`"));
        }
        if !fits || !kept && outputs.contains(old) && !locals.contains(old) || Some(old) == me.as_ref() {
            return Err(format!("`{old}` cannot be named `{new}`"));
        }
        if kept { continue; }
        if !inputs.contains(old) && !locals.contains(old) { continue; }
        // A text may hold it without a word of it being read as code.
        let parameter = |n: NodeId| tree.node(n).kind == Kind::Param && tree.name(n) == old;
        let quoted = |n: NodeId| tree.node(n).kind == Kind::Literal && tree.children(n).next().is_none() && slice(text, n).contains('{') && words(slice(text, n)).any(|w| w == old);
        if base.all().any(|n| parameter(n) || quoted(n)) {
            return Err(format!("`{old}` cannot be named `{new}`"));
        }
        let hole = crate::holes::Hole { name: new.clone(), places: Vec::new(), values: Vec::new(), ty: None, vague: false };
        let given = |n: NodeId| holes.iter().any(|h| h.places.iter().any(|p| tree.subtree(*p).contains(&n)));
        other.extend(base.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == old && !given(*n)).map(|n| (tree.node(n).start as usize, tree.node(n).end as usize, hole.at(text, n, facts))));
    }
    // Lent already, `&x` would lend what is lent.
    let again = |n: NodeId| {
        let up = tree.node(text.parents[n as usize]);
        let k = inputs.iter().position(|i| tree.node(n).kind == Kind::Name && tree.name(n) == i).filter(|k| !lent[*k].is_empty())?;
        let lends = up.kind == Kind::Unary && matches!(up.op, Op::Ref | Op::RefMut) && tree.node(n).role == Role::Value;
        lends.then(|| (up.start as usize, tree.node(n).start as usize, if lent[k] == "&" { String::new() } else { "&mut *".into() }))
    };
    let other = other.into_iter().chain(base.all().filter_map(again));
    let mut changes: Vec<_> = declares.into_iter().chain(other).chain(holes.iter().flat_map(holes_of)).filter(|c| !gone.iter().any(|g| g.0 <= c.0 && c.1 <= g.1)).collect();
    changes.extend(gone);
    // `let mut shop = …`, for what comes after it only.
    for n in outputs.iter().filter(|_| lang == Lang::Rust && !base.whole) {
        let set = base.nodes.iter().copied().find(|id| tree.node(*id).kind == Kind::Let && tree.with_role(*id, Role::Target).count() == 1 && tree.child(*id, Role::Target).is_some_and(|t| tree.name(t) == n));
        let cut = |set: NodeId| outputs.len() == 1 && early.is_none() && base.nodes.last() == Some(&set);
        let Some(set) = set.filter(|set| !cut(*set) && !base.all().any(|id| id >= set + tree.node(*set).size && tree.node(id).kind == Kind::Name && tree.name(id) == n)) else { continue };
        let at = tree.node(set).start as usize;
        if source[at..].starts_with("let mut ") && !changes.iter().any(|c| c.0 < at + 8 && at < c.1) {
            changes.push((at + 4, at + 8, String::new()));
        }
    }
    let nothing = match (outputs.is_empty(), lang) {
        (true, Lang::Python) => "return False",
        (true, _) => "return false",
        (false, Lang::Python) => "return None",
        (false, _) => "return null",
    };
    for exit in early.iter().flat_map(|e| &e[0]) {
        let start = tree.node(*exit).start as usize;
        changes.push((start, start + exits::said(base, *exit).len(), nothing.into()));
    }
    // `x = f()`, then `return x`.
    let straight = outputs.first().filter(|_| outputs.len() == 1 && early.is_none()).and_then(|n| {
        let last = base.nodes[base.nodes.len() - 1];
        let one = tree.with_role(last, Role::Target).count() == 1;
        // `T *t;` above it would be left alone.
        let apart = |id: NodeId| id != last && tree.node(id).kind == Kind::Let && tree.with_role(id, Role::Target).any(|t| tree.name(t) == n);
        if !matches!(lang, Lang::Python | Lang::Ruby) && base.all().any(apart) {
            return None;
        }
        let value = tree.child(last, Role::Value)?;
        // `const walk = (n) => … walk(n.next)`: without its name it cannot call itself.
        let again = tree.subtree(value).filter(|f| tree.node(*f).kind == Kind::Function).any(|f| tree.subtree(f).any(|k| tree.node(k).kind == Kind::Name && tree.name(k) == n));
        if again {
            return None;
        }
        let value = tree.node(value).start as usize;
        let start = line_start(source, tree.node(last).start as usize).max(from);
        let start = start + (source[start..].len() - source[start..].trim_start().len());
        let written = source.get(start..value)?.split_whitespace().collect::<Vec<_>>().join(" ");
        // `Regex p = Regex.compile(s)`: its type is what the function gives.
        let typed = !short && one && matches!(tree.node(last).kind, Kind::Let | Kind::Assign) && tree.node(last).op == Op::None && !written.contains(['(', '[', ',', '*', '&'])
            && [" =", " :="].iter().any(|e| written.strip_suffix(e).is_some_and(|w| words(w).last() == Some(n.as_str()) || words(w).any(|w| w == n) && w.contains(':')));
        (typed || ["", "const ", "let ", "var "].iter().any(|w| written == format!("{w}{} =", variable(lang, n)))).then_some((start, value))
    });
    // `resp, err := do(req)`, then `return resp, err`.
    let straight = straight.or_else(|| {
        let last = base.nodes[base.nodes.len() - 1];
        let value = tree.node(tree.child(last, Role::Value).filter(|v| tree.node(*v).kind == Kind::Call)?).start as usize;
        let start = tree.node(last).start as usize;
        let said = source.get(start..value)?.split_whitespace().collect::<Vec<_>>().join(" ");
        (lang == Lang::Go && outputs.len() > 1 && early.is_none() && [":=", "="].iter().any(|e| said == format!("{} {e}", outputs.join(", ")))).then_some((start, value))
    }).filter(|(start, value)| changes.iter().all(|c| c.1 < *start || c.0 >= *value || c.0 == *start && c.1 == *start && !c.2.contains('\n')));
    if let Some((start, value)) = straight {
        // `let x = ` put there: nothing is declared any more.
        changes.retain(|c| (c.0, c.1) != (start, start));
        changes.push((start, value, if matches!(lang, Lang::Ruby | Lang::Rust) { "" } else { "return " }.into()));
    }
    if base.bodied() && returns {
        changes.push((from, from, "return ".into()));
        changes.rotate_right(1);
    }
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
    if base.bodied() {
        // As it ended there.
        code += if source[to..].starts_with(';') { ";" } else { ending(text, facts.end) };
    }
    if straight.is_some() && lang == Lang::Rust {
        code.truncate(code.trim_end().trim_end_matches(';').len());
    }
    while let Some((_, rest)) = code.split_once('\n').filter(|(line, _)| line.trim().is_empty()) {
        code = rest.to_owned();
    }
    if inside != deep && long_strings(base) {
        return Err("a text over several lines would move".into());
    }
    let mut lines = shift(&code, &inside, &deep);
    if short {
        lines = layout::joined(&lines, lang, width);
    }
    if !outputs.is_empty() && straight.is_none() {
        let list = outputs.iter().map(|n| variable(lang, &shown(n))).collect::<Vec<_>>().join(", ");
        let list = if outputs.len() > 1 { facts.tuple.map_or("{}", |t| t.0).replace("{}", &list) } else { list };
        // Without it, each of them has the type of any of them.
        let list = if outputs.len() > 1 && lang == Lang::TypeScript { format!("{list} as const") } else { list };
        let word = if matches!(lang, Lang::Ruby | Lang::Rust) { "" } else { "return " };
        let end = if lang == Lang::Rust { "" } else { ending(text, facts.end) };
        let gap = if dress::airy(source) { "\n" } else { "" };
        lines += &format!("{gap}\n{deep}{word}{list}{end}");
    }
    if early.is_some() && outputs.is_empty() {
        let on = if lang == Lang::Python { "return True" } else { "return true" };
        lines += &format!("\n{deep}{on}{}", ending(text, facts.end));
    }
    // A failure names the line of who calls.
    if let Some(t) = moved::test_of(&params).filter(|t| !lines.trim_start().starts_with(&format!("{t}.Helper()"))) {
        lines.insert_str(0, &format!("{deep}{t}.Helper()\n"));
    }
    let shape = match (method, object || me.is_none() && lang == Lang::Ruby && !ruby_singleton) {
        (false, _) => facts.function,
        (true, true) => facts.method,
        (true, false) if rspec(text, host) => facts.method,
        (true, false) => facts.static_method,
    };
    let shape = if lang == Lang::Go { if object { facts.method } else { facts.function } } else { shape };
    let shape = &*crate::odd::headed(text, owner, shape);
    let holder = me.clone().filter(|_| object);
    // `cls`: called on an object or on the class, it is given the class.
    let on_class = |i: usize| lang == Lang::Python && Func::of(runs[i].text, inner[i][inner[i].len() - 1]).is_ok_and(|f| f.held == Held::Class);
    if holder.is_some() && (1..runs.len()).any(|i| on_class(i) != on_class(0)) {
        return Err("one has an object, the other its class".into());
    }
    let decorated = format!("@classmethod\n{{indent}}{shape}");
    let shape = if holder.is_some() && on_class(0) { decorated.as_str() } else { shape };
    if let (Some(me), Lang::Python) = (&holder, lang) { params.insert(0, me.clone()); }
    if lang == Lang::Rust && object {
        let p = tree.with_role(inner[0][inner[0].len() - 1], Role::Param).next();
        let own = p.map_or("&self".into(), |p| slice(text, p).to_owned());
        params.insert(0, if own == "&mut self" && runs.iter().all(only_reads) { "&self".into() } else { own });
    }
    // Not `func(u string)` in the method: what it is called on is written on the method.
    let receiver_text = tree.with_role(inner[0][inner[0].len() - 1], Role::Param).next().map_or("", |p| slice(text, p));
    let result = match (&result, facts.typed && lang != Lang::TypeScript) {
        (Some(t), _) if matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java) => t.clone(),
        (Some(t), _) if t.starts_with(':') => t.clone(),
        (Some(t), _) => facts.result.replace("{type}", t),
        (None, true) if lang == Lang::CSharp && asynchronous => "Task".into(),
        (None, true) if matches!(lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java) => "void".into(),
        _ => String::new(),
    };
    if lang == Lang::Rust {
        let ty_of = |p: &str| -> (String, String) {
            match p.split_once(": ") {
                Some((n, t)) => (n.trim().to_owned(), t.trim().to_owned()),
                None => (p.rsplit(' ').next().unwrap_or(p).trim_matches(['&', ' ']).to_owned(), p.to_owned()),
            }
        };
        let by_name: HashMap<String, String> = params.iter().map(|p| ty_of(p)).collect();
        let own_name = |i: usize, n: &str| if i == 0 { n.to_owned() } else { called[i - 1].get(n).cloned().unwrap_or(n.to_owned()) };
        // `body.messages.into_iter()` where `body` is given by reference, or used after.
        for (i, r) in runs.iter().enumerate() {
            let rt = &r.text.tree;
            let by_ref: HashSet<String> = by_name.iter().filter(|(_, t)| t.starts_with('&')).map(|(n, _)| own_name(i, n)).collect();
            for id in r.all().filter(|n| rt.node(*n).kind == Kind::Call) {
                let Some(callee) = rt.child(id, Role::Callee) else { continue };
                let method = rt.name(callee).rsplit('.').next().unwrap_or("");
                if !matches!(method, "into_iter" | "unwrap") {
                    continue;
                }
                let Some(recv) = rt.child(callee, Role::Object) else { continue };
                let (mut root, mut field) = (recv, false);
                while let Some(o) = rt.child(root, Role::Object) {
                    field = true;
                    root = o;
                }
                if !field {
                    continue;
                }
                let root_name = rt.name(root);
                if outputs.iter().any(|o| own_name(i, o) == root_name) {
                    return Err(format!("`{method}` moves a field of `{root_name}`, that is given back whole"));
                }
                if by_ref.contains(root_name) {
                    return Err(format!("`{method}` moves a field of `{root_name}`, given by reference"));
                }
                let call_end = rt.node(id).end;
                if r.all().any(|n| rt.node(n).kind == Kind::Name && rt.name(n) == root_name && rt.node(n).start > call_end && rt.node(n).role != Role::Target) {
                    return Err(format!("`{method}` moves a field of `{root_name}`, that is used after"));
                }
            }
        }
        // `&mut EscalatingPolicy`: a type of the project without the arguments it was declared with.
        let word_at = |ty: &str| {
            let mut out: Vec<(usize, String)> = Vec::new();
            let mut start: Option<usize> = None;
            for (i, c) in ty.char_indices().chain(std::iter::once((ty.len(), ' '))) {
                if c.is_alphanumeric() || c == '_' {
                    start.get_or_insert(i);
                } else if let Some(s) = start.take() {
                    out.push((i, ty[s..i].to_owned()));
                }
            }
            out
        };
        for ty in params.iter().map(|p| ty_of(p).1).chain(std::iter::once(result.clone())) {
            for (end, w) in word_at(&ty) {
                if !ty[..end - w.len()].ends_with("::") && project.generic_type(&w) && ty[end..].trim_start().chars().next() != Some('<') {
                    return Err(format!("`{w}` needs its type arguments"));
                }
            }
        }
        // A closure given to what wants `'static`, borrowing what the helper is given.
        let param_names: Vec<String> = inputs.iter().cloned().chain(holes.iter().map(|h| h.name.clone())).collect();
        for (i, r) in runs.iter().enumerate() {
            let rt = &r.text.tree;
            let mine: HashSet<String> = param_names.iter().map(|n| own_name(i, n)).collect();
            for id in r.all().filter(|n| rt.node(*n).kind == Kind::Call) {
                let captured = rt.with_role(id, Role::Arg).flat_map(|a| rt.subtree(a)).filter(|n| rt.node(*n).kind == Kind::Function && rt.node(*n).is(flag::LAMBDA) && !slice(r.text, *n).trim_start().starts_with("move")).any(|f| {
                    let own_params: HashSet<&str> = rt.with_role(f, Role::Param).flat_map(|p| names(r.text, p)).map(|t| rt.name(t)).collect();
                    let differs = (i == 0 && holes.iter().flat_map(|h| &h.places).any(|p| rt.subtree(f).contains(p)))
                        || rt.subtree(f).any(|n| rt.node(n).kind == Kind::Name && rt.node(n).role != Role::Target && mine.contains(rt.name(n)) && !own_params.contains(rt.name(n)));
                    differs
                });
                if !captured {
                    continue;
                }
                let Some(callee) = rt.child(id, Role::Callee) else { continue };
                let name = rt.name(callee).rsplit(['.', ':']).next().unwrap_or("");
                if moved::static_bound(project, name) {
                    return Err(format!("`{name}` needs a closure that lives for ever; it borrows a parameter"));
                }
            }
        }
        // `let tags = self.tags_by_account.entry(k).or_default(); …; self.run_on(…); … tags.clone()`
        let mut roots: HashSet<String> = HashSet::new();
        if object {
            if let Some(p) = params.first() {
                roots.insert(ty_of(p).0);
            }
        }
        for (k, inp) in inputs.iter().enumerate() {
            if lent.get(k).is_some_and(|l| l.starts_with('&')) {
                roots.insert(inp.clone());
            }
        }
        if !roots.is_empty() {
            for (i, (r, f)) in runs.iter().zip(&inner).enumerate() {
                let rt = &r.text.tree;
                let func = f[f.len() - 1];
                let (from, _) = r.range();
                let mine_roots: HashSet<String> = roots.iter().map(|x| own_name(i, x)).collect();
                for id in rt.subtree(func).filter(|n| *n < from && rt.node(*n).kind == Kind::Let) {
                    let Some(value) = rt.child(id, Role::Value) else { continue };
                    let said = slice(r.text, value);
                    let root = if let Some(rest) = said.trim_start().strip_prefix("&mut") {
                        words(rest).next().map(str::to_owned)
                    } else if let Some(m) = ["or_default(", "or_insert(", "get_mut("].iter().find_map(|m| said.find(m)) {
                        words(&said[..m]).next().map(str::to_owned)
                    } else {
                        None
                    };
                    let Some(root) = root.filter(|x| mine_roots.contains(x)) else { continue };
                    for t in rt.with_role(id, Role::Target).flat_map(|t| names(r.text, t)) {
                        let name = rt.name(t);
                        let used = rt.subtree(func).find(|n| *n >= from && rt.node(*n).kind == Kind::Name && rt.name(*n) == name);
                        // Given to the helper, it is borrowed twice in one call.
                        if let Some(u) = used {
                            let parent = rt.node(r.text.parents[u as usize]).kind;
                            if rt.node(u).role != Role::Target || parent != Kind::Let {
                                return Err(format!("`{name}` borrows `{root}` until after the call"));
                            }
                        }
                    }
                }
            }
        }
    }
    let marks = dress::carried(project, runs, &inner, host)?;
    let head = shape
        .replace("{async}", if asynchronous { "async " } else { "" })
        .replace("{name}", &name)
        .replace("{receiver}", receiver_text)
        .replace("{result}", &result)
        .replace("{indent}", &outer);
    let head = if matches!(lang, Lang::C | Lang::Cpp) && class.is_none() {
        // `static int` on its own line, `char *name`: as the function around.
        let own_line = slice(text, owner).lines().next().is_some_and(|l| !l.contains('('));
        let gap = if own_line { "\n" } else { " " };
        let named = if own_line { format!("{result}{gap}{name}") } else { dress::stars(source, &format!("{result} {name}"), &name) };
        head.replacen(&format!("{result} {name}("), &format!("{named}("), 1)
    } else {
        head
    };
    let head = match head.split_once("{params}") {
        Some((before, after)) if short && !before.contains('\n') => {
            let before = if across && lang != Lang::Python { format!("export {before}") } else { before.to_owned() };
            layout::list(lang, width, &outer, &unit, &before, &params, after)
        }
        Some((before, after)) if matches!(lang, Lang::Rust | Lang::CSharp | Lang::Kotlin | Lang::Swift | Lang::Java | Lang::C | Lang::Cpp) => {
            // What comes before it on its line, and what is added below.
            let more = if lang == Lang::Rust && across { "pub(crate) " } else { "" };
            let line = before.rsplit('\n').next().unwrap_or("");
            layout::folded(lang, width, &outer, &unit, &format!("{more}{line}"), &params, after).map_or_else(|| format!("{before}{}{after}", params.join(", ")), |list| format!("{before}{list}{after}"))
        }
        Some((before, after)) if lang == Lang::Php => format!("{before}{}{after}", dress::padded(source, &params.join(", "))),
        Some((before, after)) => format!("{before}{}{after}", params.join(", ")),
        None => head,
    };
    let head = match lang {
        Lang::Ruby => head.replace("()", ""),
        Lang::Java => head.trim_end_matches('{').to_owned() + &throws + "{",
        Lang::Kotlin if tree.node(owner).is(flag::ASYNC) => head.replacen("fun ", "suspend fun ", 1),
        Lang::Swift => {
            let more = format!("{}{}", if asynchronous { " async" } else { "" }, if throwing { " throws" } else { "" });
            let head = match head.rfind(") -> ").filter(|_| result.starts_with(" ->")).or_else(|| head.rfind(')')) {
                Some(end) => format!("{}{more}{}", &head[..=end], &head[end + 1..]),
                None => head,
            };
            let changes = object && inner.iter().zip(runs).all(|(f, r)| swift::says(r.text, f[f.len() - 1], "mutating"));
            let head = if changes { head.replacen("func ", "mutating func ", 1) } else { head };
            // Every file of the module sees it.
            if across { head.replacen("private ", "", 1) } else { head }
        }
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
    // What is built into its callers can only call what they may name.
    let shown = lang == Lang::Swift && runs.iter().zip(&inner).any(|(r, f)| f.iter().any(|f| swift::inlined(r.text, *f)));
    let head = if shown { head.replacen("private ", &format!("@usableFromInline\n{outer}internal "), 1) } else { head };
    let head = dress::marked(&head, &marks, text, owner, &outer);
    let head = if lang == Lang::Python && home.is_none() { hints::older(source, head) } else { head };
    // A mark every place shares is a mark of the new function too.
    let mut shared_marks: Option<HashSet<String>> = None;
    for (r, f) in runs.iter().zip(&inner) {
        let found: HashSet<String> = moved::marks(r, f[f.len() - 1]).into_iter().collect();
        shared_marks = Some(match shared_marks {
            None => found,
            Some(s) => s.intersection(&found).cloned().collect(),
        });
    }
    // `__global__` and `API_EXPORT` say who may call it: not true of the new one.
    let callable = |m: &str| m == "HD" || ["inline", "device", "host", "constexpr"].iter().any(|w| m.to_lowercase().contains(w));
    let head = match shared_marks {
        Some(s) => {
            let mut said: Vec<String> = s.into_iter().filter(|m| callable(m) && !head.contains(m.as_str())).collect();
            said.sort();
            // After `template <…>`, before the type.
            let at = if head.trim_start().starts_with("template") { after_angles(&head) } else { 0 };
            let (first, rest) = head.split_at(at);
            let (gap, rest) = rest.split_at(rest.len() - rest.trim_start().len());
            format!("{first}{gap}{}{rest}", said.iter().map(|m| format!("{m} ")).collect::<String>())
        }
        None => head,
    };
    for (r, f) in runs.iter().zip(&inner) {
        if let Some(m) = moved::marks(r, f[f.len() - 1]).into_iter().find(|m| !head.contains(m.as_str())) {
            return Err(format!("its function is marked `{m}`, the new one is not"));
        }
    }
    // A private method of an interface needs Java 9.
    let head = if lang == Lang::Java && class.is_some_and(|c| tree.node(c).op == Op::Interface) && words(&head).any(|w| w == "private") {
        let level = project.java_level(&text.path);
        if level.is_none_or(|l| l < 9) && !project.private_interface_method() {
            if runs.iter().all(|r| r.text.path == text.path && r.around().contains(&class.unwrap())) {
                head.replacen("private ", "", 1)
            } else {
                return Err("a private method of an interface needs Java 9".into());
            }
        } else {
            head
        }
    } else {
        head
    };
    let (head, brought) = if home.is_none() { crate::jvm::shortened(text, &head) } else { (head, Vec::new()) };
    let close = if facts.close.is_empty() { String::new() } else { format!("{outer}{}\n", facts.close) };
    let gap = if outer.is_empty() { facts.gap } else { "\n" };
    let spoken = project.chosen.borrow().as_ref().and_then(|h| h.line.clone());
    let (doc, said) = match line.filter(|_| spoken.is_none()) {
        _ if spoken.is_some() => {
            let own = |outer: &str| dress::line(text, base.span().0, outer, &name, spoken.as_deref().unwrap_or(""), width);
            if lang == Lang::Python { (String::new(), own(&deep)) } else { (own(&outer), String::new()) }
        }
        Some(l) if lang == Lang::Python => (String::new(), format!("{deep}\"\"\"{}\"\"\"\n", l.replace('"', "'"))),
        Some(l) => (format!("{outer}/** {l} */\n"), String::new()),
        None => (String::new(), String::new()),
    };
    let helper = format!("{doc}{outer}{head}\n{said}{lines}\n{close}");
    let mut edits = match &home {
        Some(home) => {
            let mut from: Vec<(&Text, Vec<(usize, usize)>)> = Vec::new();
            for r in runs {
                match from.iter_mut().find(|f| f.0.path == r.text.path) {
                    Some(f) => f.1.push(r.span()),
                    None => from.push((r.text, vec![r.span()])),
                }
            }
            let (needs, moved) = crate::carry::leave(project, home, text, &from)?;
            let mut edits = gather::put(project, home, text, &(needs + &helper))?;
            edits.extend(moved);
            edits
        }
        None => {
            let (start, pre, post) = match ruby_put {
                Some((where_, 0)) => (where_, String::new(), gap.to_owned()),
                Some((where_, 1)) => (where_, format!("{}{outer}private\n\n", if source[..where_].ends_with("\n\n") { "" } else { "\n" }), String::new()),
                Some((where_, _)) => (where_, if source[..where_].ends_with("\n\n") { String::new() } else { "\n".to_owned() }, String::new()),
                None => (at, String::new(), gap.to_owned()),
            };
            // `def self.y` is private only where the class already says so for its own.
            let privated = if ruby_singleton && class.is_some_and(|c| source[tree.node(c).start as usize..tree.node(c).end as usize].contains("private_class_method")) {
                format!("{outer}private_class_method :{name}\n")
            } else { String::new() };
            vec![Edit { path: text.path.clone(), start, end: start, text: format!("{pre}{helper}{privated}{post}") }]
        }
    };
    let path = home.as_ref().map_or(&text.path, |h| &h.path).clone();
    let any = |t: &str| words(t).any(|w| w == hints::ANY);
    if lang == Lang::Python && home.is_none() && any(&format!("{} {}", params.join(", "), result)) && !bound(text, &[0]).contains(hints::ANY) && !tree.tops().into_iter().any(|c| tree.node(c).kind == Kind::Import && any(slice(text, c))) {
        edits.push(import::taken(text, "typing", hints::ANY, None));
    }
    edits.extend(brought);
    edits.extend(anew);
    if home.is_none() {
        edits.extend(project.missing(text, &format!("{} {result}", params.join(", "))));
    }
    let mut told: HashSet<&str> = HashSet::new();
    for r in runs.iter().filter(|r| home.is_some() || away(r)) {
        if told.insert(&r.text.path) {
            match &home {
                Some(home) => edits.push(gather::taken(project, home, text, r.text, &name)?),
                None => edits.extend(import::helper(project, text, r.text, &name)?),
            }
        }
    }
    for (i, r) in runs.iter().enumerate() {
        let own = |n: &String| if i == 0 { n.clone() } else { called[i - 1].get(n).cloned().unwrap_or(n.clone()) };
        let mut args: Vec<String> = inputs.iter().zip(&lent).map(|(n, how)| format!("{how}{}", variable(lang, &own(n)))).collect();
        args.extend(holes.iter().map(|h| h.values[i].clone()));
        for (a, label) in args.iter_mut().zip(&labels) {
            a.insert_str(0, label);
        }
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
        let listed = args.join(", ");
        let listed = if lang == Lang::Php { dress::padded(&r.text.source, &listed) } else { listed };
        let call = format!("{callee}({listed})");
        let call = if lang == Lang::Ruby && args.is_empty() { callee.clone() } else { call };
        let call = match (asynchronous, lang) {
            (_, Lang::Swift) => format!("{}{}{call}", if throwing { "try " } else { "" }, if asynchronous { "await " } else { "" }),
            (false, _) => call,
            (true, Lang::Rust) => format!("{call}.await"),
            (true, _) => format!("await {call}"),
        };
        let end = ending(r.text, facts.end);
        // `if (stopped) return;`: nothing is given back.
        let gives = || runs.iter().any(|r| r.all().any(|n| r.text.tree.node(n).kind == Kind::Return && r.text.tree.children(n).next().is_some() && outside_function(r, n)));
        let line = if returns && matches!(lang, Lang::Java | Lang::CSharp | Lang::C | Lang::Go) && !gives() {
            format!("{call}{end}")
        } else if returns && !matches!(lang, Lang::Ruby | Lang::Rust) {
            format!("return {call}{end}")
        } else if returns {
            call
        } else if wanted[i].is_empty() && !outputs.iter().any(|o| crate::own::undone(project, r, &inner[i], &own(o))) {
            // What nobody reads there is told by the compiler.
            let unread = lang == Lang::Swift && !outputs.is_empty();
            format!("{}{call}{end}", if unread { "_ = " } else { "" })
        } else {
            let theirs: Vec<String> = outputs.iter().map(own).collect();
            // Go and TypeScript may not compile with a variable nobody reads.
            let shows = matches!(lang, Lang::Rust | Lang::Kotlin | Lang::Swift | Lang::CSharp | Lang::Ruby) || lang == Lang::Python && !r.text.source.contains("_(\"") && !r.text.source.contains("_('");
            let idle = |k: usize| (matches!(lang, Lang::Go | Lang::Rust) || (script || shows) && outputs.len() > 1) && !wanted[i].contains(&outputs[k]);
            // In Rust `_` drops what it is given at once, and `_file` at the end, as before.
            let nobody = |n: &String| match lang {
                Lang::Rust => format!("_{}", n.trim_start_matches('_')),
                _ if script => String::new(),
                _ => "_".to_owned(),
            };
            let bound = |n: &String| if lang == Lang::Rust && touched_after(r, inner[i][0], n) && changeable(r.text, &r.nodes, n) { format!("mut {n}") } else { variable(lang, n) };
            let list = theirs.iter().enumerate().map(|(k, n)| if idle(k) { nobody(n) } else { bound(n) }).collect::<Vec<_>>().join(", ");
            let list = list.trim_end_matches([',', ' ']).to_owned();
            let theirs: Vec<String> = theirs.into_iter().enumerate().filter(|(k, _)| !idle(*k)).map(|(_, n)| n).collect();
            let list = if outputs.len() > 1 { facts.tuple.map_or("{}", |t| t.1).replace("{}", &list) } else { list };
            // `id, err := add()` where `id` was there: without `err`, nothing is new.
            let there = |n: &String| lang == Lang::Go && already(r, n);
            let fresh = theirs.iter().filter(|n| fresh(r, n) && !there(n)).count();
            let bind = if fresh == theirs.len() {
                facts.bind.0
            } else if fresh == 0 || lang == Lang::Go {
                if fresh > 0 { facts.bind.0 } else { facts.bind.1 }
            } else {
                return Err("it declares some of what it gives, not all".into());
            };
            let again = script && theirs.iter().any(|n| assigned_after(r, inner[i][0], n));
            let bind = if again { bind.replace("const ", "let ") } else { bind.to_owned() };
            let var = lang == Lang::Swift && theirs.iter().any(|n| swift::variable(r.text, &inner[i], n) && swift::may_change(r, inner[i][0], n));
            let bind = if var { bind.replace("let ", "var ") } else { bind };
            // Java before 10 has no `var`, and what the helper gives is written on it.
            let ty = if lang == Lang::Java { result.clone() } else { theirs.first().and_then(|n| project.type_of(r.text, &inner[i], n)).unwrap_or_else(|| result.clone()) };
            let bind = if ty.ends_with('*') { bind.replace("{type} ", "{type}") } else { bind };
            let bind = bind.replace("{type}", &ty).replace("{}", &list);
            // `void* memory = ` where the file writes it so.
            let bind = match bind.strip_suffix(" = ").filter(|_| matches!(lang, Lang::C | Lang::Cpp)) {
                Some(said) => format!("{} = ", dress::stars(&r.text.source, said, &list)),
                None => bind,
            };
            format!("{bind}{call}{end}")
        };
        let (start, mut stop) = r.span();
        let mut line = line;
        if let Some((end, bind)) = outputs.first().filter(|_| (short || !matches!(lang, Lang::Rust | Lang::Swift | Lang::Ruby)) && outputs.len() == 1 && early.is_none()).and_then(|o| Some((given_back(r, &inner[i], &own(o))?, line.find(&format!("{callee}("))?))) {
            stop = end;
            let wait = if asynchronous { "await " } else { "" };
            line = format!("return {wait}{}", &line[bind..]);
        }
        // Rust: `m` that ends the function is what is called.
        if let Some((end, bind)) = outputs.first().filter(|_| lang == Lang::Rust && !short && outputs.len() == 1 && early.is_none()).and_then(|o| {
            let end = given_back(r, &inner[i], &own(o))?;
            let tail = r.text.source[stop..end].trim_start_matches(';').trim() == own(o);
            Some((end, line.find(&format!("{callee}(")).filter(|_| tail)?))
        }) {
            stop = end;
            line = line[bind..].trim_end_matches(';').to_owned();
        }
        // A closure stays one that helps the test.
        if let Some(helper) = moved::helper_of(r) {
            line.insert_str(0, &format!("{helper}\n{}", indent(&r.text.source, start)));
        }
        let mut leaving = String::new();
        if let Some(early) = &early {
            let step = indent(&r.text.source, start);
            let unit = if lang == Lang::Python { "    " } else { unit.as_str() };
            let exit = exits::said(r, early[i][0]);
            let up = r.text.tree.node(r.text.parents[early[i][0] as usize]);
            let folded = r.text.source[up.start as usize..].starts_with('{');
            let call = line.trim_end_matches(';').to_owned();
            let call = if asynchronous && script { format!("({call})") } else { call };
            let named = outputs.first().filter(|_| !wanted[i].is_empty()).map(own);
            let asked = match (&named, lang == Lang::Python, outputs.is_empty()) {
                (Some(n), true, _) => format!("if {n} is None:"),
                (Some(n), false, _) if full => format!("if (!{n})"),
                (Some(n), false, _) => format!("if ({n} === null)"),
                (None, true, true) => format!("if not {call}:"),
                (None, true, false) => format!("if {call} is None:"),
                (None, false, true) => format!("if (!{call})"),
                (None, false, false) => format!("if ({call} === null)"),
            };
            let then = if lang == Lang::Python { format!("\n{step}{unit}{exit}") } else if folded { format!(" {{\n{step}{unit}{exit}{end}\n{step}}}") } else { format!(" {exit}{end}") };
            match named {
                // `if (!f(x)) return false; return true;`
                None if outputs.is_empty() && exit.eq_ignore_ascii_case("return false") && then_true(r, inner[i][0]).is_some() => {
                    stop = then_true(r, inner[i][0]).unwrap_or(stop);
                    line = format!("return {}{end}", line.trim_end_matches(';'));
                }
                Some(_) => leaving = format!("\n{step}{asked}{then}"),
                None => (line, leaving) = (asked, then),
            }
        }
        let listed = args.join(", ");
        if let Some((before, after)) = line.split_once(&format!("{callee}({listed})")).filter(|_| short && !args.is_empty()) {
            let at = indent(&r.text.source, start);
            line = layout::list(lang, project.width(r.text), at, &unit, &format!("{before}{callee}("), &args, &format!("){after}"));
        }
        if r.bodied() {
            let value = line.strip_prefix("return ").unwrap_or(&line).trim_end_matches(';').to_owned();
            edits.push(Edit { path: r.text.path.clone(), start, end: stop, text: value });
            continue;
        }
        if let (true, Some((from, to)), Some(value)) = (returns && !asynchronous && early.is_none(), at_once(r, inner[i][0]), line.strip_prefix("return ")) {
            edits.push(Edit { path: r.text.path.clone(), start: from, end: to, text: value.trim_end_matches(';').to_owned() });
            continue;
        }
        // `int i;` above it, that nothing uses any more.
        for (from, to) in outputs.iter().chain(&bare).map(own).collect::<HashSet<_>>().iter().filter(|n| !words(&line).any(|w| w == n.as_str())).filter_map(|n| orphan(r, inner[i][0], n, stop)) {
            edits.push(Edit { path: r.text.path.clone(), start: from, end: to, text: String::new() });
        }
        let start = remarks[i].as_ref().filter(|_| common).map_or(start, |(at, _)| at + indent(&r.text.source, start).len());
        edits.push(Edit { path: r.text.path.clone(), start, end: stop, text: line + &leaving });
    }
    let how = match &home {
        Some(home) => format!("{name}, in {}, holds what {} place{} repeat", home.path, runs.len(), if runs.len() == 1 { "" } else { "s" }),
        None => format!("{name} holds what {} place{} repeat", runs.len(), if runs.len() == 1 { "" } else { "s" }),
    };
    let types = project.asked.take();
    if types.len() > ASKED {
        return Err(format!("the types of {} are not written", types.iter().map(|t| format!("`{t}`")).collect::<Vec<_>>().join(", ")));
    }
    let open = if types.is_empty() { open } else {
        let (names, name) = open.map_or_else(|| (vec![name.clone()], name.clone()), |o| (o.names, o.name));
        Some(crate::Open { name, names, types, ..Default::default() })
    };
    // Someone gave it: the file must know it.
    let odd: Option<String> = Some(()).filter(|_| hinted).and_then(|_| project.chosen.borrow().as_ref()?.types.values().find(|t| !hints::writable(text, t)).cloned());
    if let Some(t) = odd.as_ref().filter(|_| lang == Lang::Python && !source.contains("from __future__ import annotations")) {
        return Err(format!("{} does not know what `{t}` names: give a type that it imports", text.path));
    }
    let doubt = doubt.or_else(|| odd.map(|t| format!("{} does not import what `{t}` names", text.path)));
    Ok(Extracted { edits, how, name, path, doubt: doubt.or(untyped).or(line_doubt), open, takes: inputs.len() + holes.len(), differs: !holes.is_empty(), asks: Asks {
        differs: holes.iter().filter(|h| asked.contains(&h.name)).map(|h| h.name.clone()).collect(),
        values: asked,
        said: dress::said(text),
        ends: dress::ends(base).filter(|_| !returns && outputs.is_empty()),
        gives: outputs.clone(),
    }, choice: across && !base.whole })
}

/// `Any`, `tuple[int, Any]`; `dict[str, Any]` says something.
fn vague(ty: &str) -> bool {
    let all = ty.strip_prefix("tuple[").and_then(|t| t.strip_suffix(']')).unwrap_or(ty);
    let mut depth = 0;
    let cut = |c: char| {
        depth += i32::from(c == '[') - i32::from(c == ']');
        depth == 0 && matches!(c, ',' | '|')
    };
    all.split(cut).any(|t| t.trim() == hints::ANY)
}

/// Where the function ends when all that follows the run is `return true`.
fn then_true(r: &Run, function: NodeId) -> Option<usize> {
    let (tree, source) = (&r.text.tree, &r.text.source);
    let block = r.text.parents[r.nodes[0] as usize];
    let next = tree.children(block).find(|c| *c > r.nodes[r.nodes.len() - 1])?;
    let end = tree.node(next).end as usize;
    let said = slice(r.text, next).trim_end_matches(';').eq_ignore_ascii_case("return true");
    let near = source.get(r.span().1..tree.node(next).start as usize)?.trim().is_empty();
    (said && near && r.text.parents[block as usize] == function).then(|| if source[end..].starts_with(';') { end + 1 } else { end })
}

/// The line that declares `name` and nothing else, when only the run had a use for it.
fn orphan(r: &Run, function: NodeId, name: &str, stop: usize) -> Option<(usize, usize)> {
    let (tree, source) = (&r.text.tree, &r.text.source);
    let (start, _) = r.span();
    let is = |n: NodeId| tree.node(n).kind == Kind::Name && tree.name(n) == name;
    let mut around = tree.subtree(function).filter(|n| is(*n)).filter(|n| (tree.node(*n).start as usize) < start || tree.node(*n).start as usize >= stop);
    let own = around.next().filter(|n| (tree.node(*n).start as usize) < start && tree.node(*n).role == Role::Target)?;
    let set = r.text.parents[own as usize];
    let alone = around.next().is_none() && tree.node(set).kind == Kind::Let && tree.child(set, Role::Value).is_none() && tree.with_role(set, Role::Target).count() == 1;
    let (from, to) = (line_start(source, tree.node(set).start as usize), line_end(source, tree.node(set).end as usize));
    let whole = source[from..to].trim().trim_end_matches(';') == slice(r.text, set).trim().trim_end_matches(';');
    // `{`, the declaration, an empty line: the empty line goes with it.
    let blank = source[..from].trim_end().ends_with('{') && source[to..].starts_with('\n');
    (alone && whole && to + usize::from(blank) <= start).then_some((from, to + usize::from(blank)))
}

/// Where the function ends when all that follows the run is `return x`.
fn given_back(r: &Run, functions: &[NodeId], name: &str) -> Option<usize> {
    let (tree, source) = (&r.text.tree, &r.text.source);
    let block = r.text.parents[r.nodes[0] as usize];
    let last = r.nodes[r.nodes.len() - 1];
    let next = tree.children(block).find(|c| *c > last)?;
    let value = tree.child(next, Role::Value).or_else(|| tree.children(next).next()).filter(|_| tree.node(next).kind == Kind::Return)?;
    // `return x, nil` gives more.
    let alone = slice(r.text, next).trim_start_matches("return").trim().trim_end_matches(';').trim_end().trim_start_matches('$') == name;
    if !alone || tree.node(value).kind != Kind::Name || tree.name(value) != name || !source[r.span().1..tree.node(next).start as usize].trim().is_empty() {
        return None;
    }
    // Nothing else holds it.
    let outer = functions[functions.len() - 1];
    let elsewhere = tree.subtree(outer).any(|id| {
        let own = tree.node(id).kind == Kind::Name && tree.name(id) == name;
        let mut at = id;
        while own && at != NONE && tree.node(at).kind != Kind::Function { at = r.text.parents[at as usize]; }
        own && (id > next && id != value || at != functions[0])
    });
    let end = tree.node(next).end as usize;
    (!elsewhere).then(|| if source[end..].starts_with(';') { end + 1 } else { end })
}

/// Names of a file that stand for one thing in the first and for another one in
/// the copy, and are only read: each place gives its own.
fn namesakes(project: &Project, base: &Run, other: &Run, names: &HashSet<String>) -> Vec<(String, Vec<(NodeId, NodeId)>)> {
    let mut names: Vec<&String> = names.iter().filter(|n| {
        let one: HashSet<String> = [(*n).clone()].into();
        same_meanings(project, base.text, other.text, &one).is_err_and(|why| why.contains("is not the same"))
    }).collect();
    names.sort_unstable();
    let places = |r: &Run, name: &str| -> Vec<NodeId> { r.all().filter(|n| r.text.tree.node(*n).kind == Kind::Name && r.text.tree.name(*n) == name).collect() };
    // Set once, where it is declared.
    let steady = |r: &Run, name: &str| {
        let tree = &r.text.tree;
        let sets = |id: NodeId| matches!(tree.node(id).kind, Kind::Assign | Kind::Let) && tree.with_role(id, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name);
        (0..tree.nodes.len() as NodeId).filter(|id| sets(*id)).count() < 2
    };
    names.into_iter().filter_map(|name| {
        let (a, b) = (places(base, name), places(other, name));
        (!a.is_empty() && a.len() == b.len() && steady(base, name) && steady(other, name)).then(|| (name.clone(), a.into_iter().zip(b).collect()))
    }).collect()
}

/// Is `at` written inside a `class << self`? Its methods are of the class in
/// the tree, of the singleton in the text.
fn in_singleton(source: &str, at: usize) -> bool {
    let mut open: Option<usize> = None;
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim();
        let indent = line.len() - line.trim_start().len();
        if open.is_none() && text.starts_with("class <<") {
            open = Some(indent);
        } else if open == Some(indent) && text == "end" {
            open = None;
            if at < start {
                return false;
            }
        } else if open.is_some() && at >= start && at < start + line.len() {
            return true;
        }
        start += line.len();
    }
    false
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

/// A class of the file that is not made yet where the top of this code is read.
fn later(text: &Text, id: NodeId, name: &str) -> bool {
    let tree = &text.tree;
    let mut top = id;
    while text.parents[top as usize] != NONE && text.parents[top as usize] != 0 {
        top = text.parents[top as usize];
    }
    (top..tree.nodes.len() as NodeId).any(|c| tree.node(c).kind == Kind::Class && tree.name(c) == name)
}

/// The type that somebody gave.
fn told(project: &Project, name: &str) -> Option<String> {
    project.chosen.borrow().as_ref()?.types.get(name).cloned()
}

/// One type written in two ways: with or without its spaces, what may be nothing, how it is lent.
fn alike(lang: Lang, known: &str, given: &str) -> bool {
    let bare = |t: &str| {
        let t: String = t.split_whitespace().filter(|w| !matches!(*w, "const" | "readonly" | "mut" | "final")).collect();
        let t = t.trim_end_matches("|undefined").trim_end_matches("|null").trim_end_matches('?').to_owned();
        // `map[string]any`; a pointer of Go is another type.
        let t = if lang == Lang::Go { t.replace("interface{}", "any") } else { t.trim_matches(['&', '*']).trim_end_matches("[]").to_owned() };
        // A list may be taken as any of its kinds.
        if lang == Lang::Rust { t.trim_start_matches("&mut").trim_start_matches("Vec<").trim_matches(['[', ']', '>']).replace("String", "str") } else { t }
    };
    let (a, b) = (bare(known), bare(given));
    let last = |t: &str| t.rsplit(['.', ':']).next().unwrap_or("").to_owned();
    // `core::Report` and `Report`: one of them says where it is from.
    a == b || lang != Lang::Go && !a.contains('<') && !b.contains('<') && last(&a) == last(&b)
        // Its types are what they hold: a name for a part of another is one too.
        || lang == Lang::TypeScript && [&a, &b].iter().any(|t| !t.chars().all(char::is_alphanumeric))
}

/// The type that somebody gave, or what stands for it until then.
fn ask(project: &Project, name: &str) -> String {
    told(project, name).unwrap_or_else(|| {
        let mut asked = project.asked.borrow_mut();
        if !asked.iter().any(|a| a == name) {
            asked.push(name.to_owned());
        }
        format!("{UNKNOWN}{}", if name == crate::GIVES { "result" } else { name })
    })
}

/// Is one the other side of the other?
fn opposed(a: &str, b: &str) -> bool {
    const SIDES: &[[&str; 2]] = &[
        ["left", "right"], ["first", "second"], ["first", "last"], ["start", "end"], ["src", "dst"], ["source", "target"], ["old", "new"],
        ["min", "max"], ["top", "bottom"], ["up", "down"], ["before", "after"], ["in", "out"], ["input", "output"], ["x", "y"], ["row", "column"],
        ["width", "height"], ["expected", "actual"], ["request", "response"], ["reader", "writer"], ["key", "value"], ["prev", "next"], ["lo", "hi"], ["low", "high"],
    ];
    let (a, b) = (parts(a), parts(b));
    a.len() == b.len() && a.iter().zip(&b).any(|(a, b)| SIDES.iter().any(|s| a == s[0] && b == s[1] || a == s[1] && b == s[0]))
}

/// Rust: does it only read fields of `self`, so that it can borrow it as such?
fn only_reads(r: &Run) -> bool {
    const LOOKS: &[&str] = &["as_byte", "as_bytes", "as_deref", "as_ref", "as_str", "clone", "contains", "get", "is_empty", "is_none", "is_some", "iter", "len", "to_owned", "to_string", "to_vec"];
    let (tree, parents) = (&r.text.tree, &r.text.parents);
    let (from, to) = r.span();
    if r.text.source[from..to].contains("!(") {
        return false;
    }
    r.all().filter(|id| matches!(tree.node(*id).kind, Kind::This | Kind::Name) && matches!(slice(r.text, *id), "self")).all(|id| {
        let mut top = id;
        while tree.node(top).role == Role::Object && tree.node(parents[top as usize]).kind == Kind::Member {
            top = parents[top as usize];
        }
        match tree.node(top).role {
            _ if top == id => false,
            Role::Callee => LOOKS.contains(&tree.name(top)),
            Role::Arg | Role::Left | Role::Right | Role::Cond => true,
            _ => false,
        }
    })
}

/// The conditions of the preprocessor that hold at this byte. An `#else` is told with its `#if`.
pub fn conditions(source: &str, at: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in source[..at].lines().map(str::trim).filter(|l| l.starts_with('#')) {
        let word = line[1..].trim_start();
        if word.starts_with("if") {
            out.push(line.to_owned());
        } else if word.starts_with("el") {
            let of = out.pop().unwrap_or_default();
            out.push(format!("{of} {line}"));
        } else if word.starts_with("endif") {
            out.pop();
        }
    }
    out
}

/// Does the run come to it whatever happens?
fn always(r: &Run, id: NodeId) -> bool {
    let tree = &r.text.tree;
    let mut at = id;
    while !r.nodes.contains(&at) {
        at = r.text.parents[at as usize];
        if at == NONE || matches!(tree.node(at).kind, Kind::If | Kind::Loop | Kind::Switch | Kind::Case | Kind::Try | Kind::Function | Kind::Comp) || matches!(tree.node(at).op, Op::And | Op::Or) {
            return false;
        }
    }
    let first = r.nodes.iter().position(|n| *n == at).unwrap_or(0);
    r.nodes[..first].iter().all(|n| !matches!(tree.node(*n).kind, Kind::If | Kind::Loop | Kind::Switch | Kind::Try))
}

/// Something that the end of the function closes: elsewhere, it would close
/// before the rest has used it.
fn held_open(r: &Run) -> Option<String> {
    if r.whole {
        return None;
    }
    let (tree, source) = (&r.text.tree, &r.text.source);
    let (start, end) = r.span();
    let own = indent(source, start);
    let line = |words: &[&str]| source[start..end].lines().enumerate().filter(|(i, l)| *i == 0 || indent(l, 0) == own)
        .any(|(_, l)| words.iter().any(|w| l.trim_start().starts_with(w)));
    let opens = match tree.lang {
        Lang::JavaScript | Lang::TypeScript => line(&["using ", "await using "]).then_some("using"),
        Lang::CSharp => (line(&["using ", "await using "]) && !line(&["using (", "await using ("])).then_some("using"),
        Lang::Swift | Lang::Go => line(&["defer ", "defer{"]).then_some("defer"),
        _ => None,
    };
    if let Some(word) = opens {
        return Some(word.into());
    }
    // `let guard = lock.lock()?;`, `std::lock_guard<…> held(m);`
    let marks: &[&str] = match tree.lang {
        Lang::Rust => &[".lock()", ".read()", ".write()", ".borrow_mut()", ".borrow()", ".enter()", ".entered()", "guard("],
        Lang::Cpp => &["lock_guard", "unique_lock", "scoped_lock", "shared_lock"],
        _ => return None,
    };
    r.nodes.iter().filter(|n| tree.node(**n).kind == Kind::Let).find_map(|n| {
        let said = slice(r.text, *n);
        let kept = marks.iter().find(|m| tree.lang == Lang::Cpp && said.contains(**m) || said.trim_end_matches([';', '?', ' ']).trim_end_matches(".unwrap()").trim_end_matches(".await").ends_with(**m));
        let quiet = tree.lang == Lang::Rust && tree.child(*n, Role::Target).is_some_and(|t| tree.name(t).starts_with('_') && tree.name(t).len() > 1);
        kept.map(|m| (*m).to_owned()).or_else(|| quiet.then(|| tree.child(*n, Role::Target).map_or("", |t| tree.name(t)).to_owned()))
    })
}

/// Is the last statement the value of the block around it: `when (x) { A -> { …; list } }`?
fn valued(r: &Run) -> bool {
    let tree = &r.text.tree;
    if r.whole || !matches!(tree.lang, Lang::Kotlin | Lang::Swift | Lang::Rust | Lang::Ruby) {
        return false;
    }
    let last = r.nodes[r.nodes.len() - 1];
    let n = tree.node(last);
    if matches!(n.kind, Kind::Let | Kind::Assign | Kind::Return | Kind::Loop | Kind::Throw | Kind::Function | Kind::Class | Kind::Break | Kind::Continue) {
        return false;
    }
    if tree.lang == Lang::Rust && r.text.source[n.end as usize..].trim_start().starts_with(';') {
        return false;
    }
    let mut at = last;
    loop {
        let up = r.text.parents[at as usize];
        if up == NONE {
            return false;
        }
        let k = tree.node(up);
        match k.kind {
            Kind::Block if tree.children(up).last() != Some(at) => return false,
            Kind::Block if tree.lang == Lang::Swift && tree.children(up).count() > 1 => return false,
            Kind::Block | Kind::If | Kind::Switch | Kind::Case | Kind::Try | Kind::Catch => at = up,
            // The body of a test, of a page: who calls it takes nothing from it.
            Kind::Function => return k.is(flag::LAMBDA) && !sci_dup::is_test(&r.text.path),
            Kind::Loop | Kind::With | Kind::Module | Kind::Class => return false,
            _ => return true,
        }
    }
}

/// A name that nothing says to be from outside of the class around the run:
/// Swift and Kotlin do not write whose it is.
fn member(project: &Project, r: &Run, known: &HashSet<String>) -> Option<String> {
    const GIVEN: &[&str] = &[
        "print", "min", "max", "abs", "zip", "stride", "fatalError", "precondition", "preconditionFailure", "assert", "assertionFailure", "type", "debugPrint", "sequence", "repeatElement", "swap",
        "println", "listOf", "mutableListOf", "mapOf", "mutableMapOf", "setOf", "mutableSetOf", "emptyList", "emptyMap", "emptySet", "arrayOf", "check", "require", "error", "lazy", "run", "with", "to",
        "requireNotNull", "checkNotNull", "maxOf", "minOf", "buildString", "buildList", "it", "field", "true", "false", "null", "nil", "arrayListOf", "hashMapOf", "sequenceOf", "listOfNotNull", "repeat", "synchronized",
        "dump", "numericCast", "unsafeBitCast", "unsafeDowncast", "withUnsafeBytes", "withUnsafePointer", "withUnsafeMutablePointer", "withUnsafeMutableBytes", "withExtendedLifetime", "readLine",
        "withCheckedContinuation", "withCheckedThrowingContinuation", "withTaskGroup", "withThrowingTaskGroup", "withTaskCancellationHandler", "autoreleasepool", "sqrt", "pow", "floor", "ceil", "round",
        "trunc", "exp", "log", "log2", "log10", "sin", "cos", "tan", "atan", "atan2", "hypot", "fmod", "memcpy", "memset", "memcmp", "strlen", "free", "malloc", "_",
    ];
    let tree = &r.text.tree;
    let in_class = r.around().into_iter().any(|n| tree.node(n).kind == Kind::Class && tree.node(n).op != Op::Namespace);
    if !in_class {
        return None;
    }
    let tops: HashSet<&str> = tree.tops().into_iter().flat_map(|c| std::iter::once(tree.name(c)).chain(tree.with_role(c, Role::Target).map(|t| tree.name(t)))).collect();
    let mut all: Vec<String> = free(r.text, &r.nodes, known).into_iter()
        .filter(|n| n.starts_with(|c: char| c.is_lowercase() || c == '_') && !GIVEN.contains(&n.as_str()) && !tops.contains(n.as_str()))
        .filter(|n| !project.named(n).any(|(_, f)| !f.path.contains('.')))
        .collect();
    all.sort_unstable();
    all.into_iter().next()
}

/// The attributes that the run reads of its object, and where; nothing when it
/// does more with it than read them.
fn read_of(r: &Run, object: &str) -> Option<Vec<(String, Vec<NodeId>)>> {
    let tree = &r.text.tree;
    let mut all: Vec<(String, Vec<NodeId>)> = Vec::new();
    for id in r.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == object) {
        let up = r.text.parents[id as usize];
        let n = tree.node(up);
        if n.kind != Kind::Member || matches!(n.role, Role::Callee | Role::Target) || tree.node(id).role != Role::Object || !outside_function(r, id) {
            return None;
        }
        match all.iter_mut().find(|a| a.0 == tree.name(up)) {
            Some(a) => a.1.push(up),
            None => all.push((tree.name(up).to_owned(), vec![up])),
        }
    }
    Some(all)
}

/// Not in a function that the run itself declares.
fn outside_function(r: &Run, id: NodeId) -> bool {
    r.outside_function(id)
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

/// Where the first `<…>` of this text ends.
fn after_angles(text: &str) -> usize {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '<' => depth += 1,
            '>' if depth == 1 => return i + 1,
            '>' => depth -= 1,
            _ => {}
        }
    }
    0
}

/// What the macros of C do without saying it where they are used: return,
/// jump, or read a variable of the function.
fn macros(project: &Project, r: &Run) -> Result<Option<String>, String> {
    let tree = &r.text.tree;
    let known = bindings(r);
    // Moved with its `return`, a whole function returns as before.
    let returns = r.whole && has_return(r);
    let mut done: HashSet<String> = HashSet::new();
    let mut line: Option<String> = None;
    let own = project.macros(&r.text.path);
    for id in r.all() {
        let name = tree.name(id);
        if !matches!(tree.node(id).kind, Kind::Name | Kind::Type) {
            continue;
        }
        // `check_type(x);` may be a macro that returns.
        if !shouted(name) && !own.contains_key(name) && (tree.node(id).role != Role::Callee || !done.insert(name.to_owned())) {
            continue;
        }
        if let Some(d) = moved::placed(project, name)? {
            line = line.or(Some(d));
        }
        let said: HashSet<&str> = words(slice(r.text, r.text.parents[id as usize])).collect();
        for body in defined(project, name) {
            for w in words(moved::free_part(&body)) {
                if !returns && LEAVES.contains(&w) {
                    return Err(format!("the macro {name} may leave the function"));
                }
                if known.contains(w) && !said.contains(w) && !body.starts_with(&format!("({w}")) {
                    return Err(format!("the macro {name} reads `{w}`"));
                }
            }
            if matches!(tree.lang, Lang::C | Lang::Cpp) && !returns && inner_leaves(project, &body, &mut done) {
                return Err(format!("the macro {name} may leave the function"));
            }
        }
    }
    Ok(line)
}

/// What depends on the function it is written in.
const CALLERS: [&str; 17] = [
    "_getframe", "currentframe", "stack", "locals", "caller", "caller_locations", "binding", "__method__", "debug_backtrace", "func_get_args",
    "get_defined_vars", "compact", "getCallingMethodName", "__func__", "__FUNCTION__", "Caller", "__LINE__",
];
const LEAVES: [&str; 4] = ["return", "goto", "break", "continue"];

pub(crate) fn shouted(name: &str) -> bool {
    name.len() > 2 && name.chars().all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_')
}

/// What the macros of this name are replaced by.
pub(crate) fn defined(project: &Project, name: &str) -> Vec<String> {
    project.holding(name).flat_map(|path| project.macros(path).get(name).cloned().unwrap_or_default()).collect()
}

/// Every word of a macro and of those it is made of.
pub(crate) fn spread(project: &Project, name: &str, into: &mut HashSet<String>) {
    for body in defined(project, name) {
        for w in words(&body) {
            if into.insert(w.to_owned()) && shouted(w) {
                spread(project, w, into);
            }
        }
    }
}

/// Is the parameter `k` of the macro a part of a word: `L##text`?
pub(crate) fn pasted(project: &Project, name: &str, k: usize, depth: u32) -> bool {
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
            // `"shaders/" name ".spv"`: the parameter would stand between two texts.
            before.trim_end().ends_with('"') || after.trim_start().starts_with('"')
                || before.ends_with("##") || after.starts_with("##") || call.is_some_and(|(next, j)| next != name && pasted(project, next, j, depth - 1))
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

/// What sends the text of a function to a browser or to another process: there
/// nothing of the file is known.
const SENDS: [&str; 12] = [
    "evaluate", "evaluateHandle", "evaluateOnNewDocument", "addInitScript", "$eval", "$$eval", "waitForFunction", "executeScript",
    "executeAsyncScript", "execute", "browserEvaluate", "serialize",
];

/// Is the function around it given to one of these?
fn sent(r: &Run) -> bool {
    let tree = &r.text.tree;
    if !matches!(tree.lang, Lang::JavaScript | Lang::TypeScript) {
        return false;
    }
    let around = r.functions();
    if around.is_empty() {
        return false;
    }
    let sends = |call: NodeId| tree.node(call).kind == Kind::Call && tree.child(call, Role::Callee).is_some_and(|c| SENDS.contains(&tree.name(c)));
    let given: HashSet<&str> = (0..tree.nodes.len() as NodeId).filter(|c| sends(*c)).flat_map(|c| tree.with_role(c, Role::Arg)).filter(|a| tree.node(*a).kind == Kind::Name).map(|a| tree.name(a)).collect();
    around.into_iter().any(|f| sends(r.text.parents[f as usize]) || given.contains(tree.name(f)) && !tree.name(f).is_empty() || given.contains(&*r.text.name(f)))
}

/// `(() => { … })()`: a function there only to be called. Once all of it is one
/// call, that call takes its place.
fn at_once(r: &Run, function: NodeId) -> Option<(usize, usize)> {
    let tree = &r.text.tree;
    let script = matches!(tree.lang, Lang::JavaScript | Lang::TypeScript);
    let call = r.text.parents[function as usize];
    let lone = script && r.whole && call != NONE && tree.node(function).is(flag::LAMBDA) && tree.with_role(function, Role::Param).next().is_none();
    let n = tree.node(call);
    let bare = lone && n.kind == Kind::Call && tree.child(call, Role::Callee) == Some(function) && tree.with_role(call, Role::Arg).next().is_none();
    (bare && !slice(r.text, call).starts_with("(async")).then_some((n.start as usize, n.end as usize))
}

/// All of a loop that is the same everywhere: the loop goes too, and what is the
/// same beside it.
pub fn grown<'a>(runs: &[Run<'a>]) -> Option<Vec<Run<'a>>> {
    let mut out: Vec<Run> = Vec::new();
    let mut head = None;
    for r in runs {
        let (tree, parents) = (&r.text.tree, &r.text.parents);
        let block = parents[r.nodes[0] as usize];
        let up = *parents.get(block as usize)?;
        let all = tree.node(block).kind == Kind::Block && tree.children(block).count() == r.nodes.len() && !r.whole;
        if !all || up == NONE || tree.node(up).kind != Kind::Loop || tree.node(block).role != Role::Body {
            return None;
        }
        let said = r.text.source.get(tree.node(up).start as usize..tree.node(block).start as usize)?;
        if *head.get_or_insert(said) != said {
            return None;
        }
        out.push(Run { nodes: vec![up], ..r.clone() });
    }
    for before in [true, false] {
        loop {
            let next: Vec<NodeId> = out.iter().filter_map(|r| {
                let tree = &r.text.tree;
                let mut beside = tree.children(r.text.parents[r.nodes[0] as usize]);
                let id = if before { beside.take_while(|c| *c < r.nodes[0]).last() } else { let last = r.nodes[r.nodes.len() - 1]; beside.find(|c| *c > last) };
                id.filter(|id| matches!(tree.node(*id).kind, Kind::Call | Kind::Assign | Kind::Loop | Kind::If))
            }).collect();
            let same = next.len() == out.len() && next.iter().zip(&out).all(|(id, r)| slice(r.text, *id) == slice(out[0].text, next[0]));
            if !same {
                break;
            }
            for (id, r) in next.into_iter().zip(&mut out) {
                if before { r.nodes.insert(0, id) } else { r.nodes.push(id) }
            }
        }
    }
    let apart = (1..out.len()).all(|i| !out[..i].iter().any(|r| r.meets(&out[i])));
    apart.then_some(out)
}

/// Lines at the start that say what comes, or only take a value that the rest does
/// not use: they stay where they are.
pub fn peeled<'a>(runs: &[Run<'a>]) -> Vec<Run<'a>> {
    let mut out: Vec<Run> = runs.to_vec();
    // `return names, nil`: that nothing failed is for the place to say.
    let fine = |r: &Run| {
        let last = r.nodes[r.nodes.len() - 1];
        let returns = r.all().filter(|n| r.text.tree.node(*n).kind == Kind::Return && outside_function(r, *n)).count();
        r.text.tree.lang == Lang::Go && !r.whole && r.nodes.len() > 2 && returns == 1 && slice(r.text, last).strip_prefix("return ").and_then(|s| s.strip_suffix(", nil")).is_some_and(|v| v.chars().all(|c| c.is_alphanumeric() || c == '_'))
    };
    if out.iter().all(fine) {
        out.iter_mut().for_each(|r| { r.nodes.pop(); });
    }
    while out[0].nodes.len() > 2 && !out[0].whole && out.iter().all(|r| r.nodes.len() == out[0].nodes.len()) && out.iter().all(apart) {
        for r in &mut out {
            r.nodes.remove(0);
        }
    }
    out
}

fn apart(r: &Run) -> bool {
    let tree = &r.text.tree;
    let (first, rest) = (r.nodes[0], &r.nodes[1..]);
    let says = |id: NodeId| tree.node(id).kind == Kind::Call && tree.child(id, Role::Callee).is_some_and(|c| {
        let of = tree.child(c, Role::Object).map_or("", |o| tree.name(o));
        matches!(tree.name(c), "print" | "println" | "println!" | "printf" | "puts" | "Println" | "Printf" | "WriteLine" | "echo") || of == "console"
    });
    if says(first) {
        let flat = tree.with_role(first, Role::Arg).all(|a| tree.node(a).kind == Kind::Literal);
        return flat && rest.iter().filter(|id| !tree.subtree(**id).any(says)).count() > 1;
    }
    let Some((target, value)) = tree.child(first, Role::Target).zip(tree.child(first, Role::Value)).filter(|_| matches!(tree.node(first).kind, Kind::Let | Kind::Assign) && tree.node(first).op == Op::None) else { return false };
    let read = matches!(tree.node(value).kind, Kind::Member | Kind::Index) && tree.subtree(value).all(|v| matches!(tree.node(v).kind, Kind::Member | Kind::Index | Kind::Name | Kind::Literal));
    let name = tree.name(target);
    read && tree.node(target).kind == Kind::Name && !rest.iter().any(|id| tree.subtree(*id).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name))
}

/// `read(args, contact); let request = Request()`: what it gives shares no value
/// with other lines of it, that a function of two things would hide.
fn unrelated(r: &Run, gives: &str, inputs: &[String]) -> Option<String> {
    let tree = &r.text.tree;
    let of = |id: NodeId| tree.subtree(id).filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n)).collect::<HashSet<_>>();
    // `if (!ready) throw`: what comes after it needs it, whatever it names.
    let guard = |id: NodeId| tree.subtree(id).any(|n| matches!(tree.node(n).kind, Kind::Throw | Kind::Return | Kind::Continue | Kind::Break));
    let mut others: Vec<(NodeId, HashSet<&str>)> = r.nodes.iter().map(|id| (*id, of(*id))).collect();
    let at = others.iter().position(|o| o.1.contains(gives))?;
    // `const time = node.query(…); paint(node); mark(node);`: a name says one or the other.
    if at == 0 && others.len() > 2 && others[1..].iter().all(|o| !o.1.contains(gives) && !guard(o.0)) {
        return Some(format!("it does two things: nothing after its first line has to do with `{gives}`"));
    }
    let mut known = others.remove(at).1;
    while let Some(next) = others.iter().position(|o| !o.1.is_disjoint(&known)) {
        known.extend(others.remove(next).1);
    }
    let (other, _) = others.iter().find(|(id, names)| !guard(*id) && inputs.iter().any(|i| names.contains(i.as_str())))?;
    let line = cut(slice(r.text, *other).lines().next().unwrap_or(""), 61);
    Some(format!("it does two things: `{line}` has nothing to do with `{gives}`"))
}

/// Jumps and marks that only mean something where they are.
fn leaves(r: &Run, early: bool) -> Result<(), String> {
    if sent(r) {
        return Err("it runs in another place, that has only its own text".into());
    }
    stays(r, early)
}

/// The same of its own code, wherever it runs.
fn stays(r: &Run, early: bool) -> Result<(), String> {
    let tree = &r.text.tree;
    // Vitest and Jest write the text back where the call is: one place each.
    if r.all().any(|n| tree.node(n).kind == Kind::Call && tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).contains("InlineSnapshot"))) {
        return Err("a snapshot is written where it is called".into());
    }
    for id in r.all() {
        let n = tree.node(id);
        let own = || outside_function(r, id);
        match n.kind {
            Kind::Yield | Kind::YieldFrom if own() => return Err("it yields".into()),
            Kind::Goto | Kind::Label => return Err("it jumps".into()),
            Kind::Defer if !r.whole => return Err("it leaves work for the end of the function".into()),
            Kind::ScopeDecl => return Err("it declares names of another scope".into()),
            Kind::Break | Kind::Continue if labelled(r, id) => return Err("it leaves the loop around it".into()),
            Kind::Break | Kind::Continue if own() => {
                // In the text of a macro of C, no loop is around it.
                let mut at = r.text.parents[id as usize];
                let stops = |at: NodeId| tree.node(at).kind == Kind::Loop || tree.node(at).kind == Kind::Switch && n.kind == Kind::Break;
                while at != NONE && !r.nodes.contains(&at) && !stops(at) {
                    at = r.text.parents[at as usize];
                }
                let inside = at != NONE && stops(at);
                if early && n.kind == Kind::Continue && !inside {
                    continue;
                }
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

/// `continue walk`, `break 'outer`, `continue 2`, where the run does not hold that loop.
fn labelled(r: &Run, id: NodeId) -> bool {
    let said = exits::said(r, id);
    let rest = said.trim_start_matches(|c: char| c.is_ascii_lowercase());
    let label = rest.trim_start_matches('@').trim();
    let label: String = label.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '\'')).collect();
    let (from, to) = r.span();
    let held = |mark: &str| r.text.source[from..to].contains(&format!("{label}{mark}"));
    match r.text.tree.lang {
        _ if label.is_empty() => false,
        Lang::Rust if !label.starts_with('\'') => false,
        // `next value`
        Lang::Ruby | Lang::Python => false,
        Lang::Php => label != "1",
        Lang::Kotlin => !held("@ "),
        _ => !held(":") && !held(" :"),
    }
}

/// Set in some other branch before the run, and by the run before it reads it:
/// where a variable must have a value to be given, it may have none.
fn unset(r: &Run, function: NodeId, name: &str) -> bool {
    let (tree, parents) = (&r.text.tree, &r.text.parents);
    let (from, to) = r.range();
    let named: Vec<NodeId> = tree.subtree(function).filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name).collect();
    let target = |id: NodeId| tree.node(id).role == Role::Target;
    let bare = |id: NodeId| target(id) && tree.node(parents[id as usize]).kind == Kind::Let && tree.child(parents[id as usize], Role::Value).is_none();
    let above = |id: NodeId| {
        let mut at = id;
        while at != NONE && !matches!(tree.node(at).kind, Kind::Block | Kind::Case | Kind::Function) {
            at = parents[at as usize];
        }
        at != NONE && (at..at + tree.node(at).size).contains(&from)
    };
    let sets = |id: NodeId| target(id) && !bare(id) || tree.node(parents[id as usize]).op == Op::RefMut;
    named.iter().any(|id| *id < from && bare(*id))
        && named.iter().find(|id| (from..to).contains(id)).is_some_and(|id| target(*id))
        && !named.iter().any(|id| *id < from && sets(*id) && above(*id))
}

/// Every way through these statements sets the variable before it reads it.
fn settles(tree: &Tree, block: impl Iterator<Item = NodeId>, name: &str) -> bool {
    let says = |id: NodeId| tree.subtree(id).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name);
    for id in block {
        let n = tree.node(id);
        let arm = |role| tree.child(id, role).is_some_and(|a| if tree.node(a).kind == Kind::Block { settles(tree, tree.children(a), name) } else { settles(tree, std::iter::once(a), name) });
        let set = match n.kind {
            Kind::Assign => n.op == Op::None
                && tree.with_role(id, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name)
                && !tree.with_role(id, Role::Value).any(says),
            Kind::If => !tree.child(id, Role::Cond).is_some_and(says) && arm(Role::Then) && arm(Role::Else),
            Kind::With => opens(tree, id, name),
            // `for (i = 0; …)`: the first part always runs.
            Kind::Loop => tree.with_role(id, Role::Init).any(|i| settles(tree, std::iter::once(i), name)),
            _ => false,
        };
        if set || says(id) {
            return set;
        }
    }
    false
}

/// `with open(path) as f:` sets `f` before anything reads it.
fn opens(tree: &Tree, with: NodeId, name: &str) -> bool {
    let is = |n: NodeId| tree.node(n).kind == Kind::Name && tree.name(n) == name;
    let mut items = tree.with_role(with, Role::Item);
    items.find_map(|i| {
        let read = tree.with_role(i, Role::Value).any(|v| tree.subtree(v).any(is));
        (read || tree.with_role(i, Role::Target).any(|t| tree.subtree(t).any(is))).then_some(!read)
    }).unwrap_or(false)
}

/// `for (x = 0; …)`, `for x in …`: each turn of the loop has its own.
fn renews(tree: &Tree, id: NodeId, name: &str) -> bool {
    let is = |t: NodeId| tree.node(t).kind == Kind::Name && tree.name(t) == name;
    let from_start = |i: NodeId| tree.node(i).op == Op::None && tree.with_role(i, Role::Target).any(is) && !tree.with_role(i, Role::Value).any(|v| tree.subtree(v).any(is));
    tree.node(id).kind == Kind::Loop && (tree.with_role(id, Role::Target).any(is) || tree.with_role(id, Role::Init).any(from_start))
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
    // The loop, or the function that others call, around the run: what is declared
    // before it is still there the next time.
    let turns = r.around().into_iter().find(|n| *n > outer && matches!(tree.node(*n).kind, Kind::Loop | Kind::Function));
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
    let strict = matches!(tree.lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Rust);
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
    // Set once more on the way to where it is read: what the run left is lost.
    let again = |read: NodeId, name: &str| {
        let mut at = read;
        while at != NONE && at != functions[0] && tree.node(at).kind != Kind::Function {
            let up = r.text.parents[at as usize];
            if up != NONE && renews(tree, up, name) && up >= to && matches!(tree.node(at).role, Role::Body | Role::Cond | Role::Step) {
                return true;
            }
            if up != NONE && tree.node(up).kind == Kind::Block {
                let sets = |s: &NodeId| {
                    matches!(tree.node(*s).kind, Kind::Assign | Kind::Let) && tree.node(*s).op == Op::None
                        && tree.with_role(*s, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name)
                        && !tree.with_role(*s, Role::Value).any(|v| tree.subtree(v).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name))
                };
                if tree.children(up).filter(|s| *s >= to && *s < at).any(|s| sets(&s)) {
                    return true;
                }
            }
            at = up;
        }
        false
    };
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
        // `Parse(text, out value)`, `out int value`: the call sets it.
        let filled = |id: NodeId| {
            let up = r.text.parents[id as usize];
            tree.node(up).op == Op::RefMut || declared(id) && tree.node(r.text.parents[up as usize]).op == Op::RefMut
        };
        let before = seen.iter().filter(own).any(|s| s.1 < from && (s.2 && !empty(s.1) || strict && filled(s.1)));
        // PHP: what the `use` of a closure lists is written nowhere.
        let before = before || tree.lang == Lang::Php && !seen.iter().filter(own).any(|s| s.2);
        let after = seen.iter().filter(own).any(|s| s.2 && s.1 >= to);
        // `n--`, `total += x`: the target reads what was there before it writes.
        let compound = |id: NodeId| {
            let up = tree.node(r.text.parents[id as usize]);
            up.kind == Kind::Assign && up.op != Op::None
        };
        // Set by a statement of the run before anything reads it.
        let set = {
            let up = r.text.parents[first as usize];
            let assigns = matches!(tree.node(up).kind, Kind::Let | Kind::Assign) && r.nodes.contains(&up) && tree.node(up).op == Op::None;
            assigns && tree.node(first).role == Role::Target
                && !tree.with_role(up, Role::Value).any(|v| tree.subtree(v).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name))
                || settles(tree, r.nodes.iter().copied(), name)
        };
        // Set where alone it is read, and lost after that.
        let set = set || {
            let up = r.text.parents[first as usize];
            let above = r.text.parents[up as usize];
            let part = match tree.node(up).kind {
                Kind::Loop => up,
                Kind::Item if tree.node(above).kind == Kind::With => above,
                Kind::Assign if tree.node(above).kind == Kind::Loop || r.nodes.contains(&above) || tree.node(above).kind == Kind::Block => above,
                _ => NONE,
            };
            let fresh = part != NONE && tree.node(first).role == Role::Target && (from..to).contains(&part)
                && (renews(tree, part, name) || opens(tree, part, name) || tree.node(up).op == Op::None && !tree.with_role(up, Role::Value).any(|v| tree.subtree(v).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name)));
            let inside = |id: NodeId| (part..part + tree.node(part).size).contains(&id);
            fresh && seen.iter().filter(own).all(|s| !(from..to).contains(&s.1) || inside(s.1))
                && !seen.iter().filter(own).any(|s| !inside(s.1) && (!s.2 || compound(s.1)) && (s.1 >= to && !again(s.1, name) || looped && s.1 < from))
        };
        let around = before || looped && after;
        if around && !set {
            needs.push((first, name.to_owned()));
        }
        let written = seen.iter().filter(own).any(|s| s.2 && (from..to).contains(&s.1));
        // The next turn starts from what this one leaves.
        let carried = around && !set && turns.is_some_and(|t| seen.iter().filter(own).any(|s| s.2 && s.1 < t));
        let read = seen.iter().filter(own).any(|s| s.1 >= to && !s.2 && !again(s.1, name) || s.1 >= to && s.2 && tree.node(s.1).role != Role::Target || s.1 >= to && s.2 && compound(s.1) && !again(s.1, name) || looped && around && s.1 < from && (!s.2 || compound(s.1)) || carried && (!s.2 || compound(s.1)) && s.1 >= from);
        // Declared there, and set again after it: without its declaration that says nothing.
        let left = declares && seen.iter().filter(own).any(|s| declared(s.1) && (from..to).contains(&s.1)) && seen.iter().filter(own).any(|s| s.1 >= to && !declared(s.1));
        if written && (read || left) {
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
    let gives = |id: NodeId| tree.node(id).kind == Kind::Let && tree.with_role(id, Role::Target).any(|t| names(r.text, t).iter().any(|n| tree.name(*n) == name));
    let guards = |id: NodeId| crate::scopes::guards(r.text, id) && tree.child(id, Role::Cond).is_some_and(|c| tree.subtree(c).any(gives));
    r.nodes.iter().copied().any(|id| gives(id) || guards(id))
}

/// Is the variable declared in the block before the run?
fn already(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    let block = r.text.parents[r.nodes[0] as usize];
    let above = r.text.parents[block as usize];
    tree.children(block).take_while(|c| *c < r.nodes[0]).any(|c| tree.node(c).kind == Kind::Let && tree.with_role(c, Role::Target).any(|t| tree.name(t) == name))
        || tree.node(above).kind == Kind::Function && tree.with_role(above, Role::Param).any(|p| tree.name(p) == name)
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
    touched(r, r.range().1..function + r.text.tree.node(function).size, name)
}

/// May one of these nodes change the variable?
fn touched(r: &Run, all: impl Iterator<Item = NodeId>, name: &str) -> bool {
    let tree = &r.text.tree;
    let mut named = all.filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name);
    named.any(|mut id| {
        // `deps.direct.push(…)`, `model.guide = …` change it too.
        while tree.node(id).role == Role::Object && tree.node(r.text.parents[id as usize]).role != Role::Callee {
            id = r.text.parents[id as usize];
        }
        let above = tree.node(r.text.parents[id as usize]);
        tree.node(id).role == Role::Target || above.op == Op::RefMut
            || above.kind == Kind::Member && above.role == Role::Callee && !matches!(tree.name(r.text.parents[id as usize]), "len" | "is_empty" | "iter" | "get" | "contains" | "clone" | "as_ref" | "as_str" | "unwrap" | "contains_key")
    })
}

/// Methods of Rust that take their object away.
const CONSUMES: [&str; 4] = ["into_", "finalize", "finish", "build"];
const TAKES: [&str; 18] = ["unwrap", "unwrap_err", "unwrap_or", "unwrap_or_else", "unwrap_or_default", "expect", "expect_err", "ok", "err", "ok_or", "ok_or_else", "map", "map_err", "and_then", "or_else", "flatten", "join", "collect"];

/// Rust: nothing but its length and what it holds is asked of the variable.
fn only_read(r: &Run, name: &str) -> bool {
    const READS: [&str; 11] = ["len", "is_empty", "contains", "iter", "first", "last", "get", "starts_with", "ends_with", "trim", "chars"];
    let tree = &r.text.tree;
    r.all().filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name).all(|id| {
        let up = r.text.parents[id as usize];
        tree.node(id).role == Role::Object && tree.node(up).kind == Kind::Member && tree.node(up).role == Role::Callee && READS.contains(&tree.name(up))
    })
}

/// Rust: does this use take the value away? A method that takes `self` by
/// value, a function that takes it owned, or giving it away, does; lent, it
/// stays. `ty` is the type where it is read, when it is.
fn takes_away(project: &Project, r: &Run, id: NodeId, ty: Option<&str>) -> bool {
    let tree = &r.text.tree;
    let above = tree.node(r.text.parents[id as usize]);
    let own = |t: &str| t.trim().trim_start_matches('&').trim_start_matches("mut ").rsplit([':', '.', '<']).next().unwrap_or(t).to_owned();
    let owner = |path: &str| path.rsplit_once('.').map_or("", |(o, _)| o.rsplit('.').next().unwrap_or("")).to_owned();
    let by_value = |name: &str| {
        project.named(name).filter(|(u, _)| u.lang == Lang::Rust).any(|(u, f)| {
            if let Some(t) = ty.filter(|_| !owner(&f.path).is_empty()) {
                if owner(&f.path) != own(t) {
                    return false;
                }
            }
            let there = project.text(&u.path);
            let Some(there) = there.as_ref().as_ref() else { return false };
            let own = there.tree.with_role(f.node, Role::Param).find(|p| there.tree.name(*p) == "self");
            own.is_some_and(|p| !slice(there, p).trim_start().starts_with('&'))
        })
    };
    if tree.node(id).role == Role::Object && above.kind == Kind::Member && above.role == Role::Callee {
        return by_value(tree.name(r.text.parents[id as usize]));
    }
    if tree.node(id).role == Role::Arg && above.kind == Kind::Call && !above.is(flag::MACRO) {
        let Some(callee) = tree.child(r.text.parents[id as usize], Role::Callee) else { return false };
        let i = tree.with_role(r.text.parents[id as usize], Role::Arg).position(|a| a == id).unwrap_or(0);
        let name = tree.name(callee);
        let member = tree.node(callee).kind == Kind::Member;
        return project.named(name).filter(|(u, _)| u.lang == Lang::Rust).any(|(u, f)| {
            if member {
                if let Some(t) = ty.filter(|_| !owner(&f.path).is_empty()) {
                    if owner(&f.path) != own(t) {
                        return false;
                    }
                }
            }
            let there = project.text(&u.path);
            let Some(there) = there.as_ref().as_ref() else { return false };
            let own_self = there.tree.with_role(f.node, Role::Param).any(|p| there.tree.name(p) == "self");
            let Some(param) = there.tree.with_role(f.node, Role::Param).nth(i + usize::from(own_self)) else { return false };
            there.tree.child(param, Role::Type).is_some_and(|t| !slice(there, t).trim_start().starts_with('&'))
        });
    }
    // `let x = resp;`, `return resp`: the value goes with it, unless it is copied.
    tree.node(id).role == Role::Value && matches!(above.kind, Kind::Let | Kind::Assign | Kind::Entry | Kind::Return)
        && ty.is_none_or(|t| !simple(t) && !t.starts_with('&'))
}

/// Rust: every use of the variable is through its methods, its fields, a
/// reference or a macro: a reference does as well.
fn only_seen(project: &Project, r: &Run, name: &str, ty: Option<&str>) -> bool {
    let tree = &r.text.tree;
    if ty.is_some_and(|t| emptied(project, r, name, t)) {
        return false;
    }
    r.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).all(|id| {
        if takes_away(project, r, id, ty) {
            return false;
        }
        let above = tree.node(r.text.parents[id as usize]);
        // `hasher.finalize()` keeps it. A method of this type that lends
        // its receiver is no std one that takes it: it keeps it too.
        let method = tree.name(r.text.parents[id as usize]);
        let lent = ty.is_some_and(|t| {
            let own = t.trim().trim_start_matches('&').trim_start_matches("mut ").rsplit([':', '.', '<']).next().unwrap_or(t);
            project.named(method).filter(|(u, _)| u.lang == Lang::Rust).any(|(u, f)| {
                let owner = f.path.rsplit_once('.').map_or("", |(o, _)| o.rsplit('.').next().unwrap_or(""));
                if owner != own {
                    return false;
                }
                let there = project.text(&u.path);
                let Some(there) = there.as_ref().as_ref() else { return false };
                let own = there.tree.with_role(f.node, Role::Param).find(|p| there.tree.name(*p) == "self");
                own.is_some_and(|p| slice(there, p).trim_start().starts_with('&'))
            })
        });
        let kept = above.role == Role::Callee && !lent && (TAKES.contains(&method) || CONSUMES.iter().any(|w| method.starts_with(w)));
        tree.node(id).role == Role::Object && above.kind == Kind::Member && !kept
            || above.kind == Kind::Unary && above.op == Op::Ref
            || above.kind == Kind::Call && above.is(flag::MACRO) && tree.node(id).role == Role::Arg
    })
}

/// Rust: `let list = shop.list;` takes a part of it away, unless it is copied.
fn emptied(project: &Project, r: &Run, name: &str, ty: &str) -> bool {
    let (tree, parents) = (&r.text.tree, &r.text.parents);
    let copied = |t: &str| simple(t) || t.starts_with('&') && !t.starts_with("&mut") || project.class(t).is_some_and(|(u, c)| {
        project.text(&u.path).as_ref().as_ref().is_some_and(|there| {
            let start = there.tree.node(c.node).start as usize;
            let head = &there.source[crate::call::above(&there.source, line_start(&there.source, start))..there.tree.node(c.node).end as usize];
            head.split('{').next().is_some_and(|h| h.contains("derive(") && words(h).any(|w| w == "Copy"))
        })
    });
    r.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name && tree.node(*n).role == Role::Object).any(|id| {
        let part = parents[id as usize];
        let above = tree.node(parents[part as usize]);
        let given = match tree.node(part).role {
            Role::Value => matches!(above.kind, Kind::Let | Kind::Assign | Kind::Entry | Kind::Return),
            Role::Arg => above.kind == Kind::Call && !above.is(flag::MACRO),
            _ => false,
        };
        given && tree.node(part).kind == Kind::Member && project.field(r.text, ty, tree.name(part)).is_some_and(|t| !copied(&t))
    })
}

/// C#: what may be null is used there at once: whoever looked at it before did so outside.
fn unproven(project: &Project, r: &Run, functions: &[NodeId], known: &HashSet<String>) -> Option<String> {
    let tree = &r.text.tree;
    let class = std::iter::successors(Some(functions[0]), |n| Some(r.text.parents[*n as usize]).filter(|p| *p != NONE)).find(|n| tree.node(*n).kind == Kind::Class && tree.node(*n).op != Op::Namespace)?;
    let (from, to) = r.span();
    let mut seen: HashSet<&str> = HashSet::new();
    r.all().filter(|n| tree.node(*n).kind == Kind::Name && seen.insert(tree.name(*n))).find_map(|id| {
        let n = tree.node(id);
        let rest = r.text.source.get(n.end as usize..to)?;
        let used = n.start as usize >= from && n.role == Role::Object && rest.starts_with('.') && !rest.starts_with(".Value") && !rest.starts_with(".HasValue");
        let name = tree.name(id);
        let null = || if known.contains(name) { project.type_of(r.text, functions, name).is_some_and(|t| t.ends_with('?')) } else { project.nullable(tree.name(class), name) };
        (used && null()).then(|| name.to_owned())
    })
}

/// Rust: nobody reads the variable after these statements.
fn ends_there(r: &Run, functions: &[NodeId], name: &str) -> bool {
    let (tree, f) = (&r.text.tree, functions[functions.len() - 1]);
    let turns = r.around().into_iter().any(|a| a > f && matches!(tree.node(a).kind, Kind::Loop | Kind::Function));
    !turns && !(r.range().1..f + tree.node(f).size).any(|x| tree.node(x).kind == Kind::Name && tree.name(x) == name)
}

/// Is it a name in the code of these statements? A field `.x`, a comment and a plain text are none.
fn used(r: &Run, name: &str) -> bool {
    let (from, to) = r.span();
    let raw = &r.text.source[from..to];
    // `"$name"` is a text and holds one.
    let code = if matches!(r.text.tree.lang, Lang::Kotlin | Lang::Php) { raw.to_owned() } else { sci_uast::spoken(r.text.tree.lang, raw) };
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    code.match_indices(name).any(|(i, _)| {
        let before = &code[..i];
        !before.ends_with(part) && !code[i + name.len()..].starts_with(part) && (!before.ends_with('.') || before.ends_with(".."))
    })
}

/// Rust: `let mut x`, `mut x: T`.
fn changeable(text: &Text, functions: &[NodeId], name: &str) -> bool {
    let tree = &text.tree;
    functions.iter().flat_map(|f| tree.subtree(*f)).any(|id| {
        let n = tree.node(id);
        let own = n.kind == Kind::Param && tree.name(id) == name
            && slice(text, id).starts_with("mut ");
        // `let (mut shop, parent) = …`
        own || n.kind == Kind::Let && tree.with_role(id, Role::Target).any(|t| {
            tree.node(t).kind == Kind::Name && tree.name(t) == name && (slice(text, t).starts_with("mut ") || text.source[..tree.node(t).start as usize].ends_with("mut "))
        })
    })
}

/// `string | null`, `undefined | T[]`.
fn nullable(ty: &str) -> bool {
    ty.split('|').any(|p| matches!(p.trim(), "null" | "undefined"))
}

fn never_null(ty: &str) -> String {
    ty.split('|').map(str::trim).filter(|p| !matches!(*p, "null" | "undefined")).collect::<Vec<_>>().join(" | ")
}

/// Do these statements look themselves whether it is there, before anything else?
fn tested(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    let Some(first) = r.all().find(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name) else { return false };
    let after = r.text.source[tree.node(first).end as usize..].trim_start();
    let up = r.text.parents[first as usize];
    after.starts_with("?.") || after.starts_with("??") || tree.node(first).role == Role::Cond || says_there(r.text, up, name).is_some()
}

/// What this condition says of the name when it holds: that it is there, or not.
fn says_there(text: &Text, cond: NodeId, name: &str) -> Option<bool> {
    let packed: String = slice(text, cond).split_whitespace().collect();
    let packed = packed.trim_start_matches('(').trim_end_matches(')');
    let is = |form: &str| packed == form.replace('x', name);
    if text.tree.lang == Lang::Python {
        return if packed == name || is("xisnotNone") { Some(true) } else { (is("notx") || is("xisNone")).then_some(false) };
    }
    if packed == name || ["x!==null", "x!=null", "x!==undefined", "x!=undefined", "Boolean(x", "typeofx==='string'", "typeofx===\"string\""].iter().any(|f| is(f)) {
        return Some(true);
    }
    ["!x", "x===null", "x==null", "x===undefined", "x==undefined"].iter().any(|f| is(f)).then_some(false)
}

/// `if (!x) throw …` in the run: what follows it knows that `x` is there, and
/// no longer would.
fn assures(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let leaves = |n: NodeId| {
        let last = if tree.node(n).kind == Kind::Block { tree.children(n).last() } else { Some(n) };
        last.is_some_and(|l| matches!(tree.node(l).kind, Kind::Return | Kind::Throw))
    };
    let asks = |c: NodeId| slice(r.text, c).split("||").any(|p| {
        let packed: String = p.split_whitespace().collect();
        let packed = packed.trim_start_matches('(').trim_end_matches(')');
        ["!x", "x===null", "x==null", "x===undefined", "x==undefined"].iter().any(|f| packed == f.replace('x', name))
    });
    let guards = r.nodes.iter().any(|n| tree.node(*n).kind == Kind::If && tree.child(*n, Role::Then).is_some_and(leaves) && tree.child(*n, Role::Cond).is_some_and(asks));
    guards && (r.range().1..function + tree.node(function).size).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name)
}

/// Is it set or tested above these statements, so that its type may be a narrower one there?
fn looked_at(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    (function..r.nodes[0]).filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).any(|n| {
        std::iter::successors(Some(n), |n| Some(r.text.parents[*n as usize]).filter(|p| *p > function && *p != NONE)).any(|n| {
            matches!(tree.node(n).role, Role::Cond | Role::Target) || matches!(tree.node(n).op, Op::And | Op::Or | Op::Nullish)
        })
    })
}

/// Has the code around these statements found that it is there?
fn narrowed(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let all = |cond: NodeId, op: Op| {
        let mut parts = vec![cond];
        let mut out = Vec::new();
        while let Some(c) = parts.pop() {
            if tree.node(c).kind == Kind::Binary && tree.node(c).op == op {
                parts.extend([Role::Left, Role::Right].iter().filter_map(|r| tree.child(c, *r)));
            } else {
                out.push(c);
            }
        }
        out
    };
    // Set again on the way, nobody knows.
    let set = |from: NodeId| (from..r.nodes[0]).any(|n| tree.node(n).kind == Kind::Assign && tree.with_role(n, Role::Target).any(|t| tree.name(t) == name));
    let mut at = r.nodes[0];
    while at != function && at != NONE {
        let up = r.text.parents[at as usize];
        if tree.node(up).kind == Kind::If && tree.node(at).role == Role::Then
            && tree.child(up, Role::Cond).is_some_and(|c| all(c, Op::And).into_iter().any(|c| says_there(r.text, c, name) == Some(true))) {
            return !set(up);
        }
        // `if (!key) return;` above.
        if tree.node(up).kind == Kind::Block {
            let leaves = |n: NodeId| {
                let last = if tree.node(n).kind == Kind::Block { tree.children(n).last() } else { Some(n) };
                last.is_some_and(|l| matches!(tree.node(l).kind, Kind::Return | Kind::Throw | Kind::Continue | Kind::Break))
            };
            let guards = tree.children(up).take_while(|c| *c < at).any(|c| {
                !set(c) && tree.node(c).kind == Kind::If && tree.child(c, Role::Else).is_none() && tree.child(c, Role::Then).is_some_and(leaves)
                    && tree.child(c, Role::Cond).is_some_and(|c| all(c, Op::Or).into_iter().any(|c| says_there(r.text, c, name) == Some(false)))
            });
            if guards { return true; }
        }
        at = up;
    }
    false
}

/// `T?` as `T`.
fn plainly(ty: &str) -> &str {
    ty.trim_end_matches(MAYBE).trim_end_matches('?')
}

/// Is the first thing they do with it to read what it holds? It is never null there.
fn held(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    let Some(first) = r.all().find(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name) else { return false };
    let up = tree.node(r.text.parents[first as usize]);
    let after = &r.text.source[tree.node(first).end as usize..];
    let own = after.strip_prefix('.').and_then(|a| words(a).next());
    up.kind == Kind::Member && tree.node(first).role == Role::Object && always(r, first)
        && own.is_some_and(|m| !matches!(m, "Value" | "HasValue" | "GetValueOrDefault" | "let" | "also" | "run" | "apply" | "toString" | "hashCode" | "equals") && !m.starts_with("isNull") && !m.starts_with("or"))
}

/// Nothing there needs an object of the class: a `static` function does.
fn alone(project: &Project, r: &Run, known: &HashSet<String>, class: &str) -> bool {
    let tree = &r.text.tree;
    if r.all().any(|n| matches!(tree.node(n).kind, Kind::This | Kind::Super)) || project.twice(class) {
        return false;
    }
    let Some((unit, own)) = project.class(class).filter(|(u, c)| *u.path == *r.text.path && !c.partial && c.outer.is_none_or(|o| u.classes[o as usize].op == Op::Namespace)) else { return false };
    // An interface of C# gives no name to who implements it.
    let promise = |b: &str| tree.lang == Lang::CSharp && b.strip_prefix('I').is_some_and(|r| r.starts_with(char::is_uppercase));
    let mut above = project.above(class);
    above.insert(class.to_owned());
    above.retain(|c| project.class(c).is_some() || !promise(c));
    // A base that nobody can read may give any name.
    let all: Vec<_> = above.iter().map(|c| project.class(c)).collect();
    if all.iter().any(Option::is_none) || all.iter().flatten().any(|(_, c)| c.bases.iter().filter_map(crate::project::last).any(|b| project.class(b).is_none() && !promise(b))) {
        return false;
    }
    // `private static readonly`: the tree may leave these words out.
    let shared = |n: NodeId| {
        let start = tree.node(n).start as usize;
        let from = r.text.source[..start].rfind([';', '{', '}']).map_or(0, |i| i + 1);
        let own = slice(r.text, n).split(['=', '(', ';']).next().unwrap_or("");
        words(&r.text.source[from..start]).chain(words(own)).any(|w| matches!(w, "static" | "const"))
    };
    // `Object view = view("…");`: a variable does not hide the method it is named as.
    let called = r.all().filter(|n| tree.node(*n).kind == Kind::Call).filter_map(|n| tree.child(n, Role::Callee)).filter(|c| tree.node(*c).kind == Kind::Name).map(|c| tree.name(c).to_owned());
    let mut used = free(r.text, &r.nodes, known);
    used.extend(called);
    // Every object has these, whatever its class is.
    const ANY: [&str; 12] = ["getClass", "hashCode", "toString", "equals", "clone", "notify", "notifyAll", "wait", "GetType", "GetHashCode", "ToString", "MemberwiseClone"];
    used.iter().all(|n| {
        if ANY.contains(&n.as_str()) {
            return false;
        }
        // `Shop.Tests.CartTests.Count`, where the file says its namespace.
        let of = |path: &str, c: &str| path.strip_suffix(&format!("{c}.{n}")).is_some_and(|p| p.is_empty() || p.ends_with('.'));
        let method = project.named(n).any(|(u, f)| above.iter().any(|c| of(&f.path, c)) && !(*u.path == *unit.path && of(&f.path, class) && f.flags & flag::STATIC != 0));
        let field = all.iter().flatten().any(|(u, c)| c.fields.iter().any(|(f, _)| **f == **n)
            && !(c.node == own.node && u.path == unit.path && tree.children(own.node).flat_map(|b| tree.subtree(b)).any(|k| tree.node(k).kind == Kind::Let && tree.child(k, Role::Target).is_some_and(|t| tree.name(t) == n) && shared(k))));
        !method && !field
    })
}

/// A struct given by value while a pointer to it is somewhere: what is written
/// through the pointer does not reach the copy.
fn pointed(text: &Text, function: NodeId, name: &str, ty: &str) -> bool {
    const HELD: [&str; 2] = ["bytes.Buffer", "strings.Builder"];
    let tree = &text.tree;
    let own = !ty.contains('*') && !["[]", "map[", "chan ", "func("].iter().any(|s| ty.starts_with(s)) && ty.contains(|c: char| c.is_uppercase() || c == '.' || c == '_');
    // `go vet` refuses a copy of these.
    let locks = text.tree.lang == Lang::Go && (ty.starts_with("sync.") || ty.starts_with("atomic."));
    HELD.contains(&ty) || locks || own && tree.subtree(function).any(|id| {
        matches!(tree.node(id).op, Op::Ref | Op::RefMut)
            && tree.child(id, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Name && tree.name(v) == name)
    })
}

/// Does a function written there hold the variable, and one of the two sides
/// change it? The run would work on a copy, or give one.
fn meanwhile(r: &Run, functions: &[NodeId], name: &str) -> bool {
    let tree = &r.text.tree;
    let (from, to) = r.range();
    let script = matches!(tree.lang, Lang::JavaScript | Lang::TypeScript);
    // For the run, then for what is around it: held by a function, changed outside of one.
    let (mut held, mut changed) = ([false; 2], [false; 2]);
    let outer = functions[functions.len() - 1];
    let scopes = Scopes::of(r.text, outer);
    let named = |n: &NodeId| tree.node(*n).kind == Kind::Name && tree.name(*n) == name;
    let value = tree.lang == Lang::Swift && swift::variable(r.text, functions, name);
    // Another variable may have its name.
    let own = tree.subtree(outer).filter(|n| (from..to).contains(n)).find(named).and_then(|n| scopes.holder(n))
        .filter(|_| !tree.subtree(outer).any(|n| tree.node(n).kind == Kind::ScopeDecl && slice(r.text, n).contains(name)));
    for id in tree.subtree(outer).filter(named).filter(|n| own.is_none() || scopes.holder(*n) == own) {
        let side = usize::from(!(from..to).contains(&id));
        let mut writes = tree.node(id).role == Role::Target && tree.node(r.text.parents[id as usize]).kind != Kind::Let;
        let mut at = r.text.parents[id as usize];
        // `for (const row of rows)`: each turn has its own.
        writes &= !(script && tree.node(at).kind == Kind::Loop && words(&r.text.source[tree.node(at).start as usize..tree.node(id).start as usize]).any(|w| matches!(w, "const" | "let")));
        while at != NONE && tree.node(at).kind != Kind::Function {
            // `{ now = Date.now }`: what it is when nobody gives it.
            writes &= tree.node(at).role != Role::Param;
            at = r.text.parents[at as usize];
        }
        // A value: what its methods change is in the variable itself.
        writes |= value && swift::changes(r.text, id);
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

/// What a function changes inside of a value of this type is seen by who gave it.
fn held_once(project: &Project, lang: Lang, ty: &str) -> bool {
    match lang {
        Lang::Java | Lang::Kotlin | Lang::TypeScript => true,
        Lang::Go => ty.contains('*') || ty.starts_with("[]") || ty.starts_with("map["),
        Lang::CSharp => ty.ends_with("[]") || project.class(ty.trim_end_matches('?')).is_some_and(|(u, c)| {
            project.text(&u.path).as_ref().as_ref().is_some_and(|t| words(slice(t, c.node).split('{').next().unwrap_or("")).any(|w| w == "class"))
        }),
        _ => ty.contains('*') || ty.contains('&'),
    }
}

/// `const done = run(…)`, `const { done } = run(…)`, awaited or given to another function by what follows.
fn pending(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let (from, to) = r.range();
    let named = |id: NodeId| tree.node(id).kind == Kind::Name && tree.name(id) == name;
    let call = |id: NodeId| matches!(tree.node(id).kind, Kind::Let | Kind::Assign) && tree.with_role(id, Role::Target).any(|t| tree.subtree(t).any(named)) && tree.child(id, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Call);
    (from..to).any(call) && (to..function + tree.node(function).size).filter(|id| named(*id)).any(|id| {
        let up = r.text.parents[id as usize];
        tree.node(up).op == Op::Await || tree.node(id).role == Role::Arg || matches!(tree.node(up).kind, Kind::List | Kind::Return)
            || tree.node(up).kind == Kind::Member && matches!(tree.name(up), "then" | "catch" | "finally")
    })
}

/// Python: `score = {}` above, that these lines are the first to fill.
fn first_filled(r: &Run, function: NodeId, name: &str) -> bool {
    let tree = &r.text.tree;
    let (from, to) = r.range();
    let named = |id: NodeId| tree.node(id).kind == Kind::Name && tree.name(id) == name;
    let empty = |id: NodeId| tree.node(id).kind == Kind::Assign || tree.node(id).kind == Kind::Let;
    let Some(set) = (function..from).filter(|id| empty(*id) && tree.with_role(*id, Role::Target).any(named)).last() else { return false };
    let bare = tree.child(set, Role::Type).is_none() && tree.child(set, Role::Value).is_some_and(|v| matches!(tree.node(v).kind, Kind::Map | Kind::List) && tree.children(v).next().is_none());
    let fills = |id: NodeId| {
        let up = r.text.parents[id as usize];
        named(id) && (tree.node(up).kind == Kind::Index && tree.node(up).role == Role::Target
            || tree.node(up).kind == Kind::Member && tree.node(up).role == Role::Callee && matches!(tree.name(up), "append" | "add" | "update" | "extend" | "setdefault"))
    };
    bare && !(set + tree.node(set).size..from).any(fills) && (from..to).any(fills)
}

/// Is it set by a function written in the run? `given`: not by one that a list calls at once.
fn postponed(r: &Run, name: &str, given: bool) -> bool {
    const AT_ONCE: [&str; 14] = ["forEach", "map", "filter", "reduce", "some", "every", "find", "findIndex", "sort", "flatMap", "each", "replace", "from", "Promise"];
    let tree = &r.text.tree;
    let (from, _) = r.range();
    let set = |id: &NodeId| {
        let up = tree.node(r.text.parents[*id as usize]);
        tree.node(*id).kind == Kind::Name && tree.name(*id) == name && tree.node(*id).role == Role::Target && up.kind != Kind::Let
    };
    r.all().filter(set).any(|id| {
        let inside = std::iter::successors(Some(id), |n| Some(r.text.parents[*n as usize]).filter(|p| *p >= from && *p != NONE));
        inside.filter(|n| tree.node(*n).kind == Kind::Function).any(|f| {
            let call = r.text.parents[f as usize];
            let callee = tree.child(call, Role::Callee).filter(|_| tree.node(call).kind == Kind::Call);
            !(given && callee.is_some_and(|c| c == f || AT_ONCE.contains(&tree.name(c))))
        })
    })
}

fn sets_of(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().any(|id| tree.node(id).kind == Kind::Member && tree.node(id).role == Role::Target && tree.child(id, Role::Object).is_some_and(|o| tree.name(o) == name))
}

/// Does it give the variable another value? A parameter there keeps its own.
fn sets(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().any(|id| tree.node(id).role == Role::Target && tree.node(id).kind == Kind::Name && tree.name(id) == name)
}

/// Does it write inside of the variable?
fn changed(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().any(|id| {
        tree.node(id).role == Role::Target && matches!(tree.node(id).kind, Kind::Member | Kind::Index)
            && tree.subtree(id).any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name && !is_key(r, n, id))
    })
}

/// `name` in `cache[name] = x`: it is read.
fn is_key(r: &Run, name: NodeId, target: NodeId) -> bool {
    let mut at = name;
    while at != target && at != NONE {
        if r.text.tree.node(at).role == Role::Index {
            return true;
        }
        at = r.text.parents[at as usize];
    }
    false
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
    let head = tree.node(function).start as usize;
    // `const ( … )`: what it declares stands deeper than what follows.
    let deep = tree.children(tree.child(function, Role::Body)?).map(|c| tree.node(c).start as usize);
    let first = deep.filter(|s| line_start(&text.source, *s) > head).min_by_key(|s| indent(&text.source, *s).len())?;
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

/// A name for what several places do: what it does and gives, or what the tests
/// around it are about. When the code does not say it, the question to ask.
fn helper(project: &Project, about: &About, title: &str, host: NodeId, across: bool) -> Result<(String, Option<crate::Open>), String> {
    let runs = about.runs;
    let (text, tree) = (runs[0].text, &runs[0].text.tree);
    let lang = tree.lang;
    let checks = runs[0].all().any(|n| {
        tree.node(n).kind == Kind::Assert || tree.node(n).kind == Kind::Call
            && tree.child(n, Role::Callee).is_some_and(|c| {
                let name = tree.name(c).to_lowercase();
                let of = tree.child(c, Role::Object).map_or(String::new(), |o| tree.name(o).to_lowercase());
                name.starts_with("assert") || name.starts_with("expect") || of.ends_with("assert") || matches!(name.as_str(), "fatal" | "fatalf" | "errorf" | "error")
            })
    });
    let made: Vec<(String, bool)> = if about.gives.is_empty() && !about.returns && sci_dup::is_test(&text.path) {
        let mut title = title.trim_matches('_').to_owned();
        for start in ["test_", "it_"] {
            title = title.strip_prefix(start).map_or(title.clone(), str::to_owned);
        }
        let mut sure = shared(about.holders);
        if title.is_empty() || title == "test" {
            // What a whole group of tests is about is not what these lines do.
            sure = false;
            title = described(text, host).unwrap_or_else(|| "steps".into());
        }
        vec![(if checks { format!("check_{title}") } else { format!("prepare_{title}") }, sure)]
    } else {
        crate::name::names(about).into_iter().map(|n| (n.words.join("_"), n.sure)).collect()
    };
    let known: HashSet<&str> = runs.iter().flat_map(|r| words(&r.text.source)).collect();
    let free = |n: &str| !known.contains(n) && !crate::holes::kept(n) && project.vacant(text, n);
    // React looks at the name to know where hooks are called.
    let hooks = matches!(lang, Lang::JavaScript | Lang::TypeScript) && runs[0].all().any(|n| {
        tree.node(n).kind == Kind::Call && tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).strip_prefix("use").is_some_and(|r| r.starts_with(char::is_uppercase)))
    });
    if let Some(name) = project.chosen.borrow().as_ref().map(|h| &h.name) {
        if hooks && !name.strip_prefix("use").is_some_and(|r| r.starts_with(char::is_uppercase)) {
            return Err(format!("it calls hooks: its name starts with `use`, not `{name}`"));
        }
        let fits = |c: char| c.is_alphanumeric() || c == '_' || c == '$' && matches!(lang, Lang::JavaScript | Lang::TypeScript);
        // A Ruby method may end in one `?` or `!`, never both: the stem before it is the name that must fit.
        let stem = name.strip_suffix(['?', '!']).filter(|stem| lang == Lang::Ruby && !stem.is_empty()).unwrap_or(name);
        if stem.is_empty() || !stem.chars().all(fits) || stem.starts_with(|c: char| c.is_numeric()) || crate::holes::reserved(lang, name) || crate::holes::reserved(lang, stem) {
            return Err(format!("`{name}` cannot be the name of a function"));
        }
        return if !known.contains(&**name) && project.vacant(text, name) { Ok((name.clone(), None)) } else { Err(format!("`{name}` already means something there")) };
    }
    // `_load()` beside `load()`, where the class writes it so.
    let hides = !across && class_of(text, host).is_some_and(|c| {
        tree.functions().filter(|f| *f > c && *f < c + tree.node(c).size && tree.name(*f).starts_with('_') && !tree.name(*f).starts_with("__")).count() > 1
    });
    let said = |base: &str| {
        let base = styled(base, text);
        if hooks && !base.starts_with("use") {
            return base.chars().next().map_or_else(String::new, |c| format!("use{}{}", c.to_uppercase(), &base[c.len_utf8()..]));
        }
        match lang {
            Lang::CSharp => base.chars().next().map_or_else(String::new, |c| c.to_uppercase().chain(base.chars().skip(1)).collect()),
            // Another file takes it: it is not private.
            Lang::Python if !across => format!("_{base}"),
            Lang::JavaScript | Lang::TypeScript if hides => format!("_{base}"),
            _ => base,
        }
    };
    let made: Vec<(String, bool)> = made.into_iter().map(|(n, sure)| (said(&n), sure)).collect();
    if let Some((name, _)) = made.iter().find(|(n, sure)| *sure && free(n)) {
        return Ok((name.clone(), None));
    }
    let mut names: Vec<String> = Vec::new();
    for name in made.iter().map(|m| m.0.clone()).chain(crate::name::others(about).iter().map(|n| said(&n.join("_")))) {
        if free(&name) && !names.contains(&name) {
            names.push(name);
        }
    }
    names.truncate(NAMES);
    let base = &made[0].0;
    let more = if base.contains('_') { "_" } else { "" };
    let name = names.first().cloned().unwrap_or_else(|| (2..).map(|i| format!("{base}{more}{i}")).find(|n| free(n)).unwrap_or_default());
    Ok((name.clone(), Some(crate::Open { name, names, ..Default::default() })))
}

/// Names proposed when none is sure.
const NAMES: usize = 3;

/// `describe('the parser', () => …)`: the first words of the text.
fn described(text: &Text, host: NodeId) -> Option<String> {
    let tree = &text.tree;
    let mut at = host;
    while at != NONE {
        if tree.node(at).kind == Kind::Call {
            let said = tree.child(at, Role::Arg).filter(|a| tree.node(*a).op == Op::Str)?;
            let list: Vec<String> = tree.name(said).split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| w.len() > 1 && !matches!(*w, "the" | "should" | "when" | "and" | "with" | "for" | "test" | "tests" | "per" | "of" | "to" | "in"))
                .take(3).map(|w| parts(w).join("_")).collect();
            let fine = !list.is_empty() && !list[0].starts_with(|c: char| c.is_numeric());
            return fine.then(|| list.join("_"));
        }
        at = text.parents[at as usize];
    }
    None
}

/// Is what they have in common in one piece, and enough to say what they share?
fn shared(names: &[&str]) -> bool {
    let all: Vec<Vec<String>> = names.iter().map(|n| parts(n)).collect();
    let Some(first) = all.first() else { return false };
    let common: Vec<String> = first.iter().filter(|w| !matches!(w.as_str(), "test" | "it") && all.iter().all(|a| a.contains(w))).cloned().collect();
    common.iter().filter(|w| !matches!(w.as_str(), "async" | "tests" | "with" | "when" | "and" | "of" | "to" | "is" | "a" | "the")).count() > 1
        && all.iter().all(|a| a.windows(common.len()).any(|w| w == common))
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

/// A name that a part reads and that only the function around it declares: a
/// parameter whose type nobody reads (`int (*run)(void)`), a `typedef`.
fn hidden(r: &Run, function: NodeId, given: &[String], differs: &[NodeId]) -> Option<String> {
    let (text, tree) = (r.text, &r.text.tree);
    if r.whole || !matches!(tree.lang, Lang::C | Lang::Cpp | Lang::Go | Lang::Rust) {
        return None;
    }
    let body = tree.node(tree.child(function, Role::Body)?).start as usize;
    let (start, end) = (tree.node(function).start as usize, r.span().0);
    let head = text.source.get(start..body)?;
    // `*run)`, `int n,`: the name comes last; a type is no name here.
    let params = head.split_once('(').map_or("", |h| h.1).split_inclusive([',', ')', '[']).filter_map(|p| words(p.trim_end_matches([',', ')', '['])).last());
    let own = text.source.get(body..end)?.split(['\n', ';']).map(str::trim).filter_map(|l| {
        let word = words(l).next()?;
        match word {
            "typedef" => l.split_once("(*").or(l.split_once("* ")).filter(|_| l.contains(")(")).map_or_else(|| words(l).last(), |p| words(p.1).next()),
            "using" | "struct" | "enum" | "union" | "type" | "fn" => words(l).nth(1),
            _ => None,
        }
    });
    let hidden: HashSet<&str> = if matches!(tree.lang, Lang::C | Lang::Cpp) { params.chain(own).collect() } else { own.collect() };
    let set: HashSet<&str> = r.all().filter(|n| tree.node(*n).role == Role::Target).flat_map(|n| crate::view::names(text, n)).map(|n| tree.name(n)).collect();
    r.all().filter(|n| !differs.contains(n) && matches!(tree.node(*n).kind, Kind::Name | Kind::Type)).map(|n| tree.name(n))
        .find(|n| hidden.contains(n) && !set.contains(n) && !given.iter().any(|g| g == n)).map(str::to_owned)
}

/// `VARDECL(float, energy);`, `gc_var2(res, tmp);` before these statements declare
/// what they read or set, and no declaration says so.
fn by_macro(r: &Run, function: NodeId, given: &[String]) -> Option<String> {
    let tree = &r.text.tree;
    let is_name = |n: &NodeId| tree.node(*n).kind == Kind::Name;
    let mut own: HashSet<&str> = HashSet::new();
    let mut set: HashSet<&str> = HashSet::new();
    for call in tree.subtree(function).take_while(|n| *n < r.range().0).filter(|n| tree.node(*n).kind == Kind::Call) {
        let loud = tree.child(call, Role::Callee).is_some_and(|m| shouted(tree.name(m)));
        own.extend(tree.with_role(call, Role::Arg).skip(1).filter(|a| loud && is_name(a)).map(|a| tree.name(a)));
        set.extend(tree.with_role(call, Role::Arg).filter(is_name).map(|a| tree.name(a)));
    }
    let said: HashSet<String> = bound(r.text, &[0]).into_iter().chain(bound(r.text, &[function])).collect();
    r.all().filter(is_name).find(|n| {
        let name = tree.name(*n);
        let sets = tree.node(*n).role == Role::Target && tree.node(r.text.parents[*n as usize]).kind == Kind::Assign;
        !given.iter().any(|g| g == name) && !said.contains(name) && (own.contains(name) || sets && set.contains(name))
    }).map(|n| tree.name(n).to_owned())
}

/// Is `name[…][…]` declared in this file?
fn table(source: &str, name: &str) -> bool {
    source.match_indices(&format!("{name}[")).any(|(i, m)| {
        let before = source[line_start(source, i)..i].trim();
        let twice = source[i + m.len()..].split_once(']').is_some_and(|(_, rest)| rest.starts_with('['));
        twice && !before.is_empty() && before.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '*' | ':')) && !before.starts_with("return")
    })
}

/// Is this a parameter of the function?
fn receives(tree: &Tree, function: NodeId, name: &str) -> bool {
    tree.children(function).filter(|p| tree.node(*p).kind == Kind::Param).any(|p| tree.subtree(p).any(|n| tree.name(n) == name))
}
