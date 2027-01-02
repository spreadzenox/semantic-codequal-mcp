//! What a file of code holds, from its tree.
use crate::facts::{Facts, Item, Lines, Made, Named, Query, Read, Rule, Said, Shape, Table, Text};
use crate::{plain, sql, weight};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::collections::{BTreeMap, BTreeSet};

mod calls;

/// Longer texts are pages, not data.
const LONGEST: usize = 40_000;
/// Texts kept to tell what is rare.
const SHORT: usize = 80;
/// Entries read of one table.
const MOST: usize = 2_000;

pub fn facts(tree: &Tree, source: &str) -> Facts {
    let reader = Reader::new(tree, source);
    let mut out = Facts::default();
    let mut words = BTreeSet::new();
    let mut done = 0;
    let mut tests = 0;
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if reader.test(id) {
            tests = tests.max(id + node.size);
        }
        // Tests say again what they expect.
        if id < tests {
            continue;
        }
        match node.kind {
            Kind::List | Kind::Tuple | Kind::Set | Kind::Map | Kind::Composite => reader.table(id, &mut out),
            Kind::Call => reader.called(id, &mut out),
            Kind::Class => reader.class(id, &mut out),
            Kind::Switch => reader.switch(id, &mut out),
            Kind::If => reader.ifs(id, &mut out),
            Kind::Type => reader.union(id, &mut out),
            Kind::Let | Kind::Assign => reader.named(id, &mut out),
            Kind::Function => reader.rule(id, &mut out),
            Kind::Import => out.imports.push(tree.name(id).rsplit(['/', '.', ':']).find(|p| !matches!(*p, "js" | "ts" | "mjs" | "jsx" | "tsx" | "")).unwrap_or("").to_owned()),
            Kind::ImportName | Kind::Member => out.uses.push(plain::number_of(tree.name(id))),
            Kind::Name if node.role == Role::Callee => out.uses.push(plain::number_of(tree.name(id))),
            Kind::Binary if matches!(node.op, Op::Or | Op::And) => reader.chain(id, &mut out),
            _ => {}
        }
        reader.variable(id, &mut out);
        // One text cut in pieces is read once, from its top.
        if id < done || !matches!(node.kind, Kind::Literal | Kind::Template | Kind::Binary) || node.op == Op::Bool || node.op == Op::Null {
            continue;
        }
        let Some(text) = reader.constant(id) else { continue };
        done = id + node.size;
        if text.len() <= SHORT {
            words.insert(text.clone());
        }
        if !matches!(node.op, Op::Int | Op::Float) && text.len() <= LONGEST && !reader.remark(id) {
            reader.said(id, &text, &mut out);
        }
    }
    out.uses.sort_unstable();
    out.uses.dedup();
    out.hold(words.iter().map(String::as_str));
    out.sorted()
}

struct Reader<'a> {
    tree: &'a Tree,
    source: &'a str,
    parents: Vec<NodeId>,
    starts: Vec<u32>,
}

/// What starts the name of a constant given instead of its value: it is said
/// once, elsewhere.
pub const NAMED: char = '=';

/// The kind of a text that is not a query.
pub fn kind(text: &str) -> Option<Text> {
    let one = !text.contains(|c: char| c.is_whitespace() || "<>|\"'`;,=()".contains(c));
    if !one || text.len() < 5 {
        return None;
    }
    if ["http://", "https://", "wss://", "ws://"].iter().any(|s| text.starts_with(s)) {
        return Some(Text::Url);
    }
    let last = text.rsplit('/').next().unwrap_or(text);
    let extension = last.rsplit_once('.').filter(|(stem, e)| !stem.is_empty() && (2..=8).contains(&e.len()) && e.chars().all(|c| c.is_ascii_lowercase()));
    let parts = text.split('/').filter(|p| !p.is_empty() && *p != "{}" && *p != "." && *p != "..").count();
    let clean = text.chars().all(|c| c.is_alphanumeric() || "/._-{}~$@ ".contains(c)) && !text.contains("//");
    (clean && parts > 0 && (text.contains('/') && parts > 1 || extension.is_some())).then_some(Text::Path)
}

/// `RED`, `Red`: a word given for a constant.
fn capital(name: &str) -> bool {
    name.starts_with(|c: char| c.is_uppercase())
}

pub fn screaming(name: &str) -> bool {
    name.len() > 2 && capital(name) && !name.contains(char::is_lowercase)
}

impl<'a> Reader<'a> {
    fn new(tree: &'a Tree, source: &'a str) -> Self {
        let starts = std::iter::once(0).chain(source.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1)).collect();
        Self { tree, source, parents: tree.parents(), starts }
    }

    /// Whether a module or a function is there to test the others.
    fn test(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        let name = self.tree.name(id);
        let marked = || self.tree.with_role(id, Role::Decorator).any(|d| self.tree.subtree(d).any(|n| matches!(self.tree.name(n), "test" | "tests" | "Test" | "Fact" | "cfg(test)")) || self.source.get(self.tree.node(d).start as usize..self.tree.node(d).end as usize).is_some_and(|t| t.contains("cfg(test)")));
        match node.kind {
            Kind::Class => matches!(name, "tests" | "test") || marked(),
            Kind::Function => name.starts_with("test_") || marked(),
            _ => false,
        }
    }

    fn line(&self, at: u32) -> u32 {
        self.starts.partition_point(|s| *s <= at) as u32
    }

    fn lines(&self, id: NodeId) -> Lines {
        let node = self.tree.node(id);
        (self.line(node.start), self.line(node.end.max(node.start + 1) - 1))
    }

    fn up(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(self.parents[id as usize]), |p| self.parents.get(*p as usize).copied()).take_while(|p| *p != NONE)
    }

    /// The value of a constant expression, the same in every language.
    fn constant(&self, id: NodeId) -> Option<String> {
        self.value(id, 0)
    }

    fn value(&self, id: NodeId, depth: u32) -> Option<String> {
        if depth > 60 {
            return None;
        }
        let (tree, node) = (self.tree, self.tree.node(id));
        let part = |role: Role| self.value(tree.child(id, role)?, depth + 1);
        Some(match node.kind {
            Kind::Literal => match node.op {
                Op::Int | Op::Float => plain::number(tree.name(id)),
                Op::Bool | Op::Null => match tree.name(id).to_lowercase().as_str() {
                    "none" | "nil" | "nullptr" => "null".into(),
                    other => other.to_owned(),
                },
                Op::Regex => plain::pattern(tree.name(id)).to_owned(),
                Op::Undefined => return None,
                _ => plain::text(tree.name(id), tree.lang),
            },
            Kind::Template => match tree.name(id) {
                "" => plain::text(self.source.get(node.start as usize..node.end as usize)?, tree.lang),
                written => plain::text(written, tree.lang),
            },
            Kind::Binary if matches!(node.op, Op::Add | Op::Concat) => {
                let (left, right) = (part(Role::Left), part(Role::Right));
                let text = |side: Role| tree.child(id, side).is_some_and(|s| matches!(tree.node(s).op, Op::Str) || matches!(tree.node(s).kind, Kind::Template | Kind::Binary));
                match (left, right) {
                    (Some(a), Some(b)) if text(Role::Left) || text(Role::Right) => a + &b,
                    (Some(a), None) if text(Role::Left) => a + "{}",
                    (None, Some(b)) if text(Role::Right) => "{}".to_owned() + &b,
                    _ => return None,
                }
            }
            // `24 * 3600 * 1000`, `64 << 20`
            Kind::Binary if matches!(node.op, Op::Mul | Op::Shl) => {
                let (a, b) = (part(Role::Left)?.parse::<f64>().ok()?, part(Role::Right)?.parse::<f64>().ok()?);
                (if node.op == Op::Mul { a * b } else { a * b.exp2() }).to_string()
            }
            Kind::Unary if node.op == Op::Neg => format!("-{}", part(Role::Value)?),
            Kind::Unary if matches!(node.op, Op::Ref | Op::NonNull) => part(Role::Value)?,
            Kind::Cast => part(Role::Value)?,
            // `Status.Open`, `Status::Open`
            Kind::Member if capital(tree.name(id)) => {
                let object = tree.child(id, Role::Object)?;
                let named = tree.node(object).kind == Kind::Name && capital(tree.name(object));
                let join = if tree.lang == Lang::Rust { "::" } else { "." };
                named.then(|| format!("={}{join}{}", tree.name(object), tree.name(id)))?
            }
            Kind::Name if screaming(tree.name(id)) => format!("={}", tree.name(id)),
            // A tuple of constants is one value.
            Kind::Tuple | Kind::List | Kind::Composite if depth > 0 && node.size < 12 => {
                let parts: Option<Vec<String>> = tree.children(id).filter(|c| tree.node(*c).role == Role::Child).map(|c| self.value(c, depth + 1)).collect();
                parts?.join(" ")
            }
            Kind::Call if depth > 0 && node.size < 12 => self.joined(id, depth)?,
            _ => return None,
        })
    }

    /// A text alone on its line says something to people.
    fn remark(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        let parent = self.parents[id as usize];
        parent == NONE || node.role == Role::Child && matches!(self.tree.node(parent).kind, Kind::Block | Kind::Module)
    }

    /// The name of what holds `id`, and whether other files can import it.
    fn holder(&self, id: NodeId) -> (String, bool) {
        let tree = self.tree;
        let mut below = id;
        let mut name = None;
        for p in self.up(id) {
            let node = tree.node(p);
            let role = tree.node(below).role;
            let found = match node.kind {
                Kind::Let | Kind::Assign if role == Role::Value => tree.child(p, Role::Target).map(|t| tree.name(t).to_owned()),
                Kind::Entry if role == Role::Value => match tree.name(p) {
                    "" => tree.child(p, Role::Key).and_then(|k| self.constant(k)),
                    word => Some(word.to_owned()),
                },
                Kind::NamedArg | Kind::Param => Some(tree.name(p).to_owned()),
                Kind::Binary if node.op.compares() => tree.child(p, Role::Left).filter(|l| *l != below).map(|l| self.said_of(l)),
                Kind::Function => {
                    let own = tree.name(p);
                    if own.is_empty() {
                        below = p;
                        continue;
                    }
                    return (name.unwrap_or_else(|| format!("{own}()")), false);
                }
                Kind::Class if name.is_none() && !tree.name(p).is_empty() => Some(tree.name(p).to_owned()),
                _ => None,
            };
            if name.is_none() {
                name = found.filter(|n| !n.is_empty());
            }
            below = p;
        }
        let shared = name.is_some();
        (name.unwrap_or_default(), shared)
    }

    /// The last name of what is compared: `a.b.kind` is `kind`.
    fn said_of(&self, id: NodeId) -> String {
        let tree = self.tree;
        let node = tree.node(id);
        match node.kind {
            Kind::Name | Kind::Member => tree.name(id).trim_start_matches(['$', '@']).to_owned(),
            // `row['kind']`, `row.get('kind')`
            Kind::Index => tree.child(id, Role::Index).and_then(|i| self.constant(i)).unwrap_or_default(),
            Kind::Call => {
                let arg = tree.child(id, Role::Arg).filter(|a| tree.node(*a).op == Op::Str || matches!(tree.node(*a).kind, Kind::Name | Kind::Member | Kind::Call | Kind::Binary));
                match (arg, tree.child(id, Role::Callee)) {
                    (Some(a), _) if tree.node(a).kind == Kind::Literal => self.constant(a).unwrap_or_default(),
                    (Some(a), Some(c)) if tree.node(c).kind == Kind::Name => self.said_of(a),
                    // `kind.trim()`
                    (_, Some(c)) => tree.child(c, Role::Object).map_or_else(String::new, |o| self.said_of(o)),
                    _ => String::new(),
                }
            }
            Kind::Binary => tree.child(id, Role::Left).map_or_else(String::new, |l| self.said_of(l)),
            Kind::Unary | Kind::Cast => tree.child(id, Role::Value).map_or_else(String::new, |l| self.said_of(l)),
            _ => String::new(),
        }
    }

    fn push(&self, id: NodeId, shape: Shape, items: Vec<Item>, out: &mut Facts) {
        // A small dict of an error, returned, is the shape of an answer, not
        // a table the project holds twice: `return {"ok": False, "error": …}`.
        if shape == Shape::Map && items.len() <= 4 {
            let parent = self.parents[id as usize];
            if parent != NONE && self.tree.node(parent).kind == Kind::Return {
                let keys: BTreeSet<String> = items.iter().map(|i| plain::folded(&i.key)).collect();
                if keys.contains("ok") && keys.contains("error") {
                    return;
                }
            }
        }
        if items.len() > 1 {
            let (name, shared) = self.holder(id);
            let typed = self.tree.node(id).kind == Kind::Composite && self.tree.children(id).any(|c| self.tree.node(c).kind == Kind::Entry && !self.tree.name(c).is_empty());
            // `new Chart(at, { … })`, `route([{ … }])`
            let around = self.up(id).find(|p| !matches!(self.tree.node(*p).kind, Kind::List | Kind::Tuple));
            let given = shape == Shape::Map && !shared && around.is_some_and(|p| self.tree.node(p).kind == Kind::Call);
            let sets = |p: NodeId| match self.tree.node(p).kind {
                Kind::Binary => self.tree.node(p).op.compares(),
                Kind::Call | Kind::Member => {
                    let name = self.tree.child(p, Role::Callee).map_or(self.tree.name(p), |c| self.tree.name(c));
                    let name = name.rsplit(['.', ':']).next().unwrap_or("").to_lowercase();
                    name.ends_with("set") || name.ends_with("setof") || name.starts_with("includ") || name.starts_with("contain") || name.starts_with("indexof") || name == "in_array"
                }
                _ => false,
            };
            let ordered = matches!(self.tree.node(id).kind, Kind::List | Kind::Tuple | Kind::Composite) && !around.is_some_and(sets);
            let made = if given { Made::Given } else if typed { Made::Record } else { Made::Table };
            let around = if name.ends_with("()") { self.around(id) } else { String::new() };
            let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
            out.tables.push(Table { name, lines: self.lines(id), shape, items, shared, made, ordered, around, local });
        }
    }

    /// What stands around this table in the statement holding it, the table
    /// itself left out and its function's name blanked: two functions may
    /// hold one table and treat it otherwise in that statement. What else
    /// the functions do is not how they treat the table.
    fn around(&self, id: NodeId) -> String {
        let tree = self.tree;
        for p in self.up(id) {
            let node = *tree.node(p);
            if node.kind != Kind::Function {
                continue;
            }
            let own = tree.name(p);
            if own.is_empty() {
                continue;
            }
            if node.end - node.start > 8000 {
                return String::new();
            }
            // The statement in p that holds it, not one inside a lambda in it.
            let span = self
                .up(id)
                .take_while(|a| *a != p)
                .find(|a| {
                    let parent = self.parents[*a as usize];
                    if parent == NONE || !matches!(tree.node(parent).kind, Kind::Block | Kind::Module) {
                        return false;
                    }
                    let mut x = *a;
                    while x != p && x != NONE {
                        if tree.node(x).kind == Kind::Function {
                            return false;
                        }
                        x = self.parents[x as usize];
                    }
                    true
                })
                .unwrap_or(p);
            let node = *tree.node(span);
            let Some(text) = self.source.get(node.start as usize..node.end as usize) else { return String::new() };
            // A node may stand outside what holds it in the tree: a mark written before its class.
            if tree.node(id).start < node.start || tree.node(id).end > node.end {
                return String::new();
            }
            let at = ((tree.node(id).start - node.start) as usize)..((tree.node(id).end - node.start) as usize);
            let mut blanked = String::with_capacity(text.len() + 2);
            blanked.push_str(&text[..at.start]);
            blanked.push_str("{}");
            blanked.push_str(&text[at.end..]);
            let mut out = String::new();
            let mut last = 0;
            let mut start = None;
            let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
            for (at, c) in blanked.char_indices().chain(std::iter::once((blanked.len(), ' '))) {
                match (start, word(c)) {
                    (None, true) => start = Some(at),
                    (Some(from), false) => {
                        if &blanked[from..at] == own {
                            out.push_str(&blanked[last..from]);
                            out.push('F');
                            last = at;
                        }
                        start = None;
                    }
                    _ => {}
                }
            }
            out.push_str(&blanked[last..]);
            return out.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        String::new()
    }

    fn table(&self, id: NodeId, out: &mut Facts) {
        self.entries(id, self.tree.children(id).filter(|c| self.tree.node(*c).role == Role::Child), out);
    }

    fn entries(&self, id: NodeId, children: impl Iterator<Item = NodeId>, out: &mut Facts) {
        let tree = self.tree;
        // A tuple of constants inside a table is one of its entries.
        let (mut keyed, mut plain) = (Vec::new(), Vec::new());
        let mut others = 0;
        for child in children.take(MOST) {
            let node = tree.node(child);
            match node.kind {
                Kind::Entry => {
                    let key = match tree.name(child) {
                        "" => tree.child(child, Role::Key).and_then(|k| self.constant(k)),
                        word => Some(word.to_owned()),
                    };
                    match key {
                        Some(key) => keyed.push(Item { key, value: tree.child(child, Role::Value).and_then(|v| self.value(v, 1)) }),
                        None => others += 1,
                    }
                }
                Kind::Tuple | Kind::List | Kind::Composite => match self.pair(child) {
                    Some(item) => keyed.push(item),
                    None => others += 1,
                },
                Kind::Map => match self.option(child) {
                    Some(item) => keyed.push(item),
                    None => others += 1,
                },
                Kind::Call => match self.two(child) {
                    Some(item) => keyed.push(item),
                    None => others += 1,
                },
                _ => match self.constant(child) {
                    Some(key) => plain.push(Item { key, value: None }),
                    None => others += 1,
                },
            }
        }
        if keyed.len() > plain.len() {
            self.push(id, Shape::Map, keyed, out);
        } else if others <= plain.len() / 2 {
            self.push(id, Shape::Set, plain, out);
        }
    }

    /// `("a", 1)` in a list of pairs.
    fn pair(&self, id: NodeId) -> Option<Item> {
        let tree = self.tree;
        let mut parts = tree.children(id).filter(|c| tree.node(*c).role == Role::Child);
        let first = parts.next().filter(|f| tree.node(*f).op == Op::Str || tree.node(*f).kind == Kind::Member)?;
        let key = self.constant(first)?;
        let rest: Option<Vec<String>> = parts.map(|p| self.value(p, 1)).collect();
        let value = rest.map(|r| r.join(" ")).filter(|r| !r.is_empty());
        Some(Item { key, value })
    }

    /// `{value: "a", label: "A"}` in a list of choices.
    fn option(&self, id: NodeId) -> Option<Item> {
        const KEYS: &[&str] = &["value", "id", "key", "code", "slug", "name", "type"];
        const SAYS: &[&str] = &["label", "name", "title", "text", "description", "value"];
        let tree = self.tree;
        let held: BTreeMap<&str, Option<String>> = tree.children(id).filter(|c| tree.node(*c).kind == Kind::Entry).map(|c| (tree.name(c), tree.child(c, Role::Value).and_then(|v| self.constant(v)))).collect();
        let of = |names: &[&str], but: &str| names.iter().filter(|n| **n != but).find_map(|n| Some((*n, held.get(n)?.clone()?))).map(|(n, v)| (n.to_owned(), v));
        let (name, key) = of(&KEYS, "")?;
        Some(Item { key, value: of(&SAYS, &name).map(|v| v.1) })
    }

    /// An enumeration, or a class that only holds constants.
    fn class(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let bases = tree.with_role(id, Role::Base).any(|b| tree.name(b).contains("Enum"));
        let is_enum = tree.node(id).op == Op::Enum || bases;
        let mut items = Vec::new();
        let mut others = 0;
        for body in tree.with_role(id, Role::Body) {
            for child in tree.children(body).take(MOST) {
                let target = matches!(tree.node(child).kind, Kind::Let | Kind::Assign).then(|| tree.child(child, Role::Target)).flatten();
                let value = tree.child(child, Role::Value).and_then(|v| self.constant(v));
                match target {
                    Some(t) if is_enum || value.is_some() && screaming(tree.name(t)) => items.push(Item { key: tree.name(t).to_owned(), value }),
                    _ => others += 1,
                }
            }
        }
        if !is_enum && others > items.len() || items.len() < 2 {
            return;
        }
        let shape = if items.iter().all(|i| i.value.is_none()) { Shape::Set } else { Shape::Map };
        let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
        out.tables.push(Table { name: tree.name(id).to_owned(), lines: self.lines(id), shape, items, shared: !tree.node(id).is(flag::PRIVATE) && !local, made: Made::Table, ordered: false, around: String::new(), local });
    }

    /// `case 'a': return 'A'` is an entry of a table.
    fn switch(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let mut items = Vec::new();
        for case in tree.with_role(id, Role::Case) {
            let gives = tree.child(case, Role::Body).and_then(|b| {
                let mut inside = tree.children(b);
                let only = inside.next()?;
                let only = if matches!(tree.node(only).kind, Kind::Return | Kind::Assign) { tree.child(only, Role::Value)? } else { only };
                self.constant(only)
            });
            for key in tree.with_role(case, Role::Pattern).flat_map(|p| self.patterns(p)) {
                items.push(Item { key, value: gives.clone() });
            }
        }
        let shape = if items.iter().filter(|i| i.value.is_some()).count() * 2 > items.len() { Shape::Map } else { Shape::Set };
        let name = tree.child(id, Role::Subject).map(|s| self.said_of(s)).filter(|n| !n.is_empty());
        if items.len() > 2 {
            let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
            out.tables.push(Table { name: name.unwrap_or_else(|| self.holder(id).0), lines: self.lines(id), shape, items, shared: false, made: Made::Branches, ordered: false, around: String::new(), local });
        }
    }

    /// `if (x == 'a') return 'A'; if (x == 'b') return 'B'` is a table too.
    fn ifs(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let parent = self.parents[id as usize];
        if parent == NONE || tree.node(id).role == Role::Else {
            return;
        }
        let siblings: Vec<NodeId> = tree.children(parent).skip_while(|c| *c != id).take_while(|c| tree.node(*c).kind == Kind::If).collect();
        // Told from the first of them.
        let before = tree.children(parent).take_while(|c| *c != id).last();
        if before.is_some_and(|b| tree.node(b).kind == Kind::If && self.arm(b).is_some_and(|a| self.arm(id).is_some_and(|b| a.0 == b.0))) {
            return;
        }
        let mut items = Vec::new();
        let mut of = None;
        let mut last = id;
        'all: for mut one in siblings {
            loop {
                let Some((name, item)) = self.arm(one).filter(|a| of.as_ref().is_none_or(|n| *n == a.0)) else { break 'all };
                of = Some(name);
                items.push(item);
                last = one;
                let more = tree.child(one, Role::Else).map(|e| if tree.node(e).kind == Kind::Block { e + 1 } else { e });
                match more.filter(|e| tree.nodes.get(*e as usize).is_some_and(|n| n.kind == Kind::If)) {
                    Some(next) => one = next,
                    None => break,
                }
            }
        }
        if let (Some(name), true) = (of, items.len() > 2) {
            let (holder, _) = self.holder(id);
            let name = if holder.is_empty() { name } else { holder };
            let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
            out.tables.push(Table { name, lines: (self.lines(id).0, self.lines(last).1), shape: Shape::Map, items, shared: false, made: Made::Branches, ordered: false, around: String::new(), local });
        }
    }

    /// What `if (x == 'a') return 'A'` compares, and its entry.
    fn arm(&self, id: NodeId) -> Option<(String, Item)> {
        let tree = self.tree;
        let cond = tree.child(id, Role::Cond).filter(|c| tree.node(*c).op == Op::Eq)?;
        let key = tree.child(cond, Role::Right).and_then(|r| self.constant(r))?;
        let name = tree.child(cond, Role::Left).map(|l| self.said_of(l)).filter(|n| !n.is_empty())?;
        let then = tree.child(id, Role::Then)?;
        let only = if tree.node(then).kind == Kind::Block { tree.children(then).next()? } else { then };
        let given = matches!(tree.node(only).kind, Kind::Return | Kind::Assign).then(|| tree.child(only, Role::Value)).flatten()?;
        Some((name, Item { key, value: Some(self.constant(given)?) }))
    }

    fn patterns(&self, id: NodeId) -> Vec<String> {
        match self.constant(id) {
            Some(one) => vec![one],
            None if matches!(self.tree.node(id).kind, Kind::Binary | Kind::Tuple | Kind::List) => self.tree.children(id).flat_map(|c| self.patterns(c)).collect(),
            None => Vec::new(),
        }
    }

    /// `'a' | 'b' | 'c'` as a type.
    fn union(&self, id: NodeId, out: &mut Facts) {
        let quoted = |t: &&&str| t.len() > 2 && t.starts_with(['"', '\'']) && t.ends_with(['"', '\'']);
        let parts: Vec<&str> = self.tree.name(id).split('|').filter(|p| !p.is_empty()).collect();
        let items: Vec<Item> = parts.iter().filter(quoted).map(|p| Item { key: p[1..p.len() - 1].to_owned(), value: None }).collect();
        if items.len() > 2 && items.len() + 2 > parts.len() {
            let name = self.holder(id).0;
            let named = self.up(id).find(|p| matches!(self.tree.node(*p).kind, Kind::Let | Kind::Assign | Kind::Param)).and_then(|p| match self.tree.node(p).kind {
                Kind::Param => Some(self.tree.name(p).to_owned()),
                _ => self.tree.child(p, Role::Target).map(|t| self.tree.name(t).to_owned()),
            });
            let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
            let shared = !local;
            out.tables.push(Table { name: named.unwrap_or(name), lines: self.lines(id), shape: Shape::Set, items, shared, made: Made::Type, ordered: false, around: String::new(), local });
        }
    }

    /// `x == 'a' || x == 'b' || x == 'c'` is a set.
    fn chain(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let node = tree.node(id);
        let parent = self.parents[id as usize];
        if parent != NONE && tree.node(parent).kind == Kind::Binary && tree.node(parent).op == node.op {
            return;
        }
        let wanted = if node.op == Op::Or { Op::Eq } else { Op::Ne };
        let mut sets = BTreeMap::<String, Vec<Item>>::new();
        let mut todo = vec![id];
        while let Some(next) = todo.pop() {
            let one = tree.node(next);
            if one.kind == Kind::Binary && one.op == node.op {
                todo.extend(tree.children(next));
            } else if one.kind == Kind::Binary && one.op == wanted {
                if let (Some(left), Some(key)) = (tree.child(next, Role::Left), tree.child(next, Role::Right).and_then(|r| self.constant(r))) {
                    sets.entry(self.said_of(left)).or_default().push(Item { key, value: None });
                }
            }
        }
        for (name, items) in sets.into_iter().filter(|s| s.1.len() > 2) {
            let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
            out.tables.push(Table { name, lines: self.lines(id), shape: Shape::Set, items, shared: false, made: Made::Branches, ordered: false, around: String::new(), local });
        }
    }

    /// `cfg(feature = "x")`: a word for the compiler.
    fn built(&self, name: &str) -> bool {
        self.tree.lang == Lang::Rust && (name == "feature" || name.starts_with("target_"))
    }

    /// A constant with a name.
    fn named(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let (Some(target), Some(value)) = (tree.child(id, Role::Target), tree.child(id, Role::Value)) else { return };
        // `#[cfg(feature = "x")]`
        let name = tree.name(target).trim_start_matches('$');
        if self.built(name) || self.up(id).any(|p| tree.node(p).role == Role::Decorator) {
            return;
        }
        let local = self.up(id).any(|p| tree.node(p).kind == Kind::Function);
        // What a field holds before it is given something else is not a constant.
        let field = || self.up(id).find(|p| tree.node(*p).kind == Kind::Class).is_some_and(|c| tree.node(c).op != Op::Enum);
        let typed = !matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php | Lang::Go | Lang::Rust);
        if typed && !screaming(name) && !tree.node(id).is(flag::STATIC) && !tree.node(id).is(flag::VALUED) && field() {
            return;
        }
        if name.len() < 3 || local && !screaming(name) || tree.node(value).kind == Kind::Name {
            return;
        }
        let held = value;
        let (value, regex) = match self.compiled(value) {
            Some(pattern) => (pattern, true),
            None => match self.constant(value).filter(|v| !v.is_empty() && v.len() < 2000) {
                Some(text) => (text, tree.node(value).op == Op::Regex),
                None => return,
            },
        };
        let value = if regex && self.anchored(held) { plain::whole(&value) } else { value };
        let number = value.parse::<f64>().is_ok();
        if matches!(value.as_str(), "true" | "false" | "null") || sql::is(&value) {
            return;
        }
        let kind = if regex { Text::Pattern } else if number { Text::Number } else { kind(&value).unwrap_or(Text::Word) };
        // A list wrapped in `as const` reads as one text: it stays a list.
        let mut root = held;
        while matches!(tree.node(root).kind, Kind::Cast) || tree.node(root).kind == Kind::Unary && matches!(tree.node(root).op, Op::Ref | Op::NonNull) {
            match tree.child(root, Role::Value) {
                Some(next) => root = next,
                None => break,
            }
        }
        let list = !regex && matches!(tree.node(root).kind, Kind::List | Kind::Tuple | Kind::Set | Kind::Map | Kind::Composite);
        // A case of the enumeration around it, when no function is between.
        let enum_case = self.up(id).find(|p| matches!(tree.node(*p).kind, Kind::Class | Kind::Function)).is_some_and(|p| {
            tree.node(p).kind == Kind::Class && (tree.node(p).op == Op::Enum || tree.with_role(p, Role::Base).any(|b| tree.name(b).contains("Enum")))
        });
        // Not visible: marked private, held by a private class, or, in Python, named with a leading underscore.
        let hidden = tree.node(id).is(flag::PRIVATE)
            || self.up(id).any(|p| tree.node(p).kind == Kind::Class && tree.node(p).is(flag::PRIVATE))
            || tree.lang == Lang::Python && name.starts_with('_') && !name.ends_with("__");
        out.named.push(Named { name: name.to_owned(), value, line: self.line(tree.node(id).start), kind, shared: !local && !hidden, list, enum_case, local });
    }

    /// `re.compile("…")`, `new RegExp("…")`, `Regex::new("…").unwrap()`
    fn compiled(&self, id: NodeId) -> Option<String> {
        let tree = self.tree;
        let node = tree.node(id);
        match node.kind {
            Kind::Unary => self.compiled(tree.child(id, Role::Value)?),
            Kind::Call => {
                if let Some(text) = self.regular(id) {
                    return self.constant(text).filter(|t| t.len() > 3);
                }
                let callee = tree.child(id, Role::Callee)?;
                let whole: String = tree.subtree(callee).map(|n| tree.name(n)).collect::<Vec<_>>().join(".").to_lowercase();
                let regex = whole.contains("regex") || whole.contains("compile") && whole.contains("re") || whole.contains("pattern");
                let arg = tree.with_role(id, Role::Arg).find(|a| matches!(tree.node(*a).kind, Kind::Literal | Kind::Template | Kind::Binary));
                match (regex, arg) {
                    (true, Some(arg)) => self.constant(arg).filter(|t| t.len() > 3),
                    // `.unwrap()` around it.
                    _ => tree.child(callee, Role::Object).filter(|o| tree.node(*o).kind == Kind::Call).and_then(|o| self.compiled(o)),
                }
            }
            _ => None,
        }
    }

    /// Whether this text is the key side of a table entry, a case, or a pair.
    fn is_key(&self, id: NodeId) -> bool {
        let tree = self.tree;
        let parent = self.parents[id as usize];
        if parent == NONE {
            return false;
        }
        if tree.node(parent).kind == Kind::Entry && tree.node(id).role == Role::Key {
            return true;
        }
        if matches!(tree.node(parent).kind, Kind::Tuple | Kind::List | Kind::Composite)
            && tree.children(parent).find(|c| tree.node(*c).role == Role::Child) == Some(id)
        {
            let above = self.parents[parent as usize];
            if above != NONE && matches!(tree.node(above).kind, Kind::List | Kind::Tuple | Kind::Set | Kind::Map | Kind::Composite) {
                return true;
            }
        }
        let mut at = id;
        loop {
            let above = self.parents[at as usize];
            if above == NONE {
                return false;
            }
            if tree.node(above).kind == Kind::Case {
                return true;
            }
            if !matches!(tree.node(above).kind, Kind::Tuple | Kind::List | Kind::Binary | Kind::Set) {
                return false;
            }
            at = above;
        }
    }

    /// A pattern, an address, a path or a query.
    fn said(&self, id: NodeId, text: &str, out: &mut Facts) {
        let tree = self.tree;
        let node = tree.node(id);
        let lines = self.lines(id);
        let local = self.up(id).any(|p| self.tree.node(p).kind == Kind::Function);
        let parent = self.parents[id as usize];
        let compared = self.up(id).take_while(|p| self.tree.node(*p).kind != Kind::Function).any(|p| {
            let around = self.tree.node(p);
            around.kind == Kind::Binary && around.op.compares()
        });
        let listed = parent != NONE && matches!(self.tree.node(parent).kind, Kind::List | Kind::Tuple | Kind::Set | Kind::Composite) && node.role == Role::Child;
        if node.op == Op::Regex {
            let name = self.holder(id).0;
            let text = if self.anchored(id) { plain::whole(text) } else { text.to_owned() };
            return out.said.push(Said { text, kind: Text::Pattern, name, lines, key: self.is_key(id), local, compared, listed });
        }
        if text.len() > 12 && (sql::is(text) || text.trim_start().starts_with("--") && sql::statements(text).iter().any(|(_, s)| sql::is(s))) {
            let name = self.holder(id).0;
            let several = sql::statements(text);
            let own = lines.1 > lines.0;
            for (at, statement) in several {
                let (query, lists) = sql::read(statement);
                // Its lines are those of the text when that is how it is written.
                let line = |at: usize| lines.0 + if own { text[..at].matches('\n').count() as u32 } else { 0 };
                let from = line(at);
                for list in lists {
                    let last = if list.shape == Shape::Columns { line(at + statement.len()) } else { line(at + list.at) };
                    out.tables.push(Table { name: list.name, lines: (line(at + list.at).min(lines.1), last.min(lines.1)), shape: list.shape, items: list.items, shared: list.shape == Shape::Columns, made: Made::Table, ordered: false, around: String::new(), local });
                }
                let to = if text.contains('\n') { line(at + statement.trim_end().len()).min(lines.1) } else { lines.1 };
                out.queries.push(Query { sql: query, name: name.clone(), lines: (from, to.max(from)) });
            }
            return;
        }
        let pattern = self.argument_of(id).is_some_and(|c| c.contains("regex") || c.starts_with("preg_") || c == "re.compile" || c.starts_with("re.") || c.contains("pattern")) || self.matched(id, text);
        // A text of this project alone may repeat a constant.
        let own = || ((6..200).contains(&text.len()) && weight::text(text) >= 0.5).then_some(Text::Word);
        let kind = if pattern { Some(Text::Pattern) } else { kind(text).or_else(own) };
        if let Some(kind) = kind {
            let name = self.holder(id).0;
            if self.built(&name) {
                return;
            }
            let text = if pattern && self.anchored(id) { plain::whole(text) } else { text.to_owned() };
            out.said.push(Said { text, kind, name, lines, key: self.is_key(id), local, compared, listed });
        }
    }

    /// The function a text is given to first, in lower case.
    fn argument_of(&self, id: NodeId) -> Option<String> {
        let tree = self.tree;
        let call = *self.parents.get(id as usize)?;
        if call == NONE || tree.node(call).kind != Kind::Call || tree.child(call, Role::Arg) != Some(id) {
            return None;
        }
        let callee = tree.child(call, Role::Callee)?;
        let mut names: Vec<&str> = tree.subtree(callee).map(|n| tree.name(n)).collect();
        names.reverse();
        Some(names.join(".").to_lowercase())
    }

    /// `os.environ.get("X")`, `process.env.X`, `getenv("X")`, `ENV["X"]`
    fn variable(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let node = tree.node(id);
        let is_env = |o: NodeId| {
            let name = tree.name(o).trim_start_matches('$');
            matches!(name, "environ" | "env" | "ENV" | "_ENV") && !(name == "env" && tree.node(o).kind == Kind::Name)
        };
        let (key, default) = match node.kind {
            Kind::Index => match tree.child(id, Role::Object) {
                Some(o) if is_env(o) => (tree.child(id, Role::Index), None),
                _ => return,
            },
            Kind::Member => match tree.child(id, Role::Object) {
                Some(o) if is_env(o) && screaming(tree.name(id)) => (Some(id), None),
                _ => return,
            },
            Kind::Call => {
                let Some(callee) = tree.child(id, Role::Callee) else { return };
                let of_env = tree.child(callee, Role::Object).is_some_and(is_env) && matches!(tree.name(callee), "get" | "fetch");
                let direct = matches!(tree.name(callee).to_lowercase().as_str(), "getenv" | "lookupenv" | "getenvironmentvariable" | "var" | "env" | "env!" | "option_env!");
                // `var` and `env` are common names.
                let direct = direct && (tree.name(callee).len() > 5 || tree.child(callee, Role::Object).is_some_and(|o| tree.name(o) == "env") || tree.lang == Lang::Php && tree.name(callee) == "env");
                if !of_env && !direct {
                    return;
                }
                let mut args = tree.with_role(id, Role::Arg);
                (args.next(), args.next().and_then(|d| self.constant(d)))
            }
            _ => return,
        };
        let Some(key) = key else { return };
        let (variable, by_name) = match tree.node(key).kind {
            Kind::Member if key == id => (tree.name(id).to_owned(), false),
            Kind::Name | Kind::Member => (tree.name(key).to_owned(), true),
            _ => match self.constant(key) {
                Some(text) => (text, false),
                None => return,
            },
        };
        // Written, not read.
        let parent = self.parents[id as usize];
        if node.role == Role::Target || parent != NONE && tree.node(parent).kind == Kind::Delete {
            return;
        }
        let or = (parent != NONE && tree.node(parent).kind == Kind::Binary && matches!(tree.node(parent).op, Op::Or | Op::Nullish) && node.role == Role::Left).then(|| tree.child(parent, Role::Right).and_then(|r| self.constant(r))).flatten();
        let function = self.up(id).filter(|p| tree.node(*p).kind == Kind::Function).find(|p| !tree.name(*p).is_empty());
        let mut parsers = BTreeSet::new();
        let mut others = BTreeSet::new();
        for n in function.into_iter().flat_map(|f| tree.subtree(f)) {
            if tree.node(n).kind == Kind::Call {
                let name = tree.child(n, Role::Callee).map_or("", |c| tree.name(c));
                if ["load", "loads", "parse", "safe_load", "decode", "from_str", "Unmarshal", "json_decode", "Deserialize", "read_text", "readFileSync", "readFile", "ReadFile", "read_to_string"].contains(&name) {
                    parsers.insert(name.to_owned());
                }
            }
            if matches!(tree.name(n), "environ" | "getenv" | "Getenv" | "env" | "ENV") {
                others.insert(n);
            }
        }
        out.reads.push(Read {
            variable,
            by_name,
            default: default.or(or),
            name: function.map_or_else(|| self.holder(id).0, |f| tree.name(f).to_owned()),
            lines: function.map_or_else(|| self.lines(id), |f| self.lines(f)),
            parsers: parsers.into_iter().collect(),
            size: function.map_or(0, |f| tree.node(f).size),
            others: others.len() as u32,
        });
    }

    /// What a function compares, and with which constants.
    fn rule(&self, id: NodeId, out: &mut Facts) {
        let tree = self.tree;
        let node = tree.node(id);
        if tree.name(id).is_empty() || node.is(flag::DECLARATION) || node.size > 3_000 {
            return;
        }
        let (mut constants, mut names, mut calls) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut keep = |text: String| {
            if !matches!(text.as_str(), "" | "0" | "1" | "-1" | "true" | "false" | "null") && text.len() < SHORT {
                constants.insert(text);
            }
        };
        for n in tree.subtree(id) {
            let one = tree.node(n);
            match one.kind {
                Kind::Binary if one.op.compares() => {
                    for side in tree.children(n) {
                        let kind = tree.node(side).kind;
                        match self.constant(side) {
                            Some(_) if kind == Kind::Name => {
                                names.insert(tree.name(side).to_owned());
                            }
                            Some(text) => keep(text),
                            None if matches!(kind, Kind::Tuple | Kind::Set | Kind::List) => tree.children(side).filter_map(|c| self.constant(c)).for_each(&mut keep),
                            None => {
                                names.insert(self.said_of(side));
                            }
                        }
                    }
                }
                Kind::Case => tree.with_role(n, Role::Pattern).flat_map(|p| self.patterns(p)).for_each(&mut keep),
                Kind::Call => {
                    if let Some(callee) = tree.child(n, Role::Callee) {
                        calls.insert(tree.name(callee).to_owned());
                    }
                }
                // `minutes=15`: a limit given by name.
                Kind::NamedArg => {
                    let value = tree.child(n, Role::Value).filter(|v| matches!(tree.node(*v).op, Op::Int | Op::Float));
                    value.and_then(|v| self.constant(v)).into_iter().for_each(&mut keep);
                }
                Kind::Name if screaming(tree.name(n)) => {
                    names.insert(tree.name(n).to_owned());
                }
                Kind::Literal | Kind::Template | Kind::Binary if one.op != Op::Regex => {
                    let parent = tree.node(self.parents[n as usize]);
                    if parent.kind == Kind::Binary && parent.op == Op::Add {
                        continue;
                    }
                    let Some(text) = self.constant(n).filter(|t| t.len() > 12 && sql::is(t)) else { continue };
                    let (query, lists) = sql::read(&text);
                    for (column, value) in query.compared {
                        names.insert(column);
                        keep(value);
                    }
                    lists.into_iter().filter(|l| l.shape == Shape::Set).flat_map(|l| l.items).for_each(|i| keep(i.key));
                    names.extend(query.conditions.iter().filter_map(|c| c.split(' ').next()).map(str::to_owned));
                    // What fills its holes stands next to it.
                    let call = self.up(n).find(|p| tree.node(*p).kind == Kind::Call);
                    let given = call.into_iter().flat_map(|c| tree.with_role(c, Role::Arg)).filter(|a| matches!(tree.node(*a).kind, Kind::Tuple | Kind::List));
                    given.flat_map(|g| tree.children(g)).filter(|c| tree.node(*c).kind == Kind::Literal).filter_map(|c| self.constant(c)).for_each(&mut keep);
                }
                _ => {}
            }
        }
        names.remove("");
        if constants.len() > 1 {
            out.rules.push(Rule {
                name: tree.name(id).to_owned(),
                lines: self.lines(id),
                constants: constants.into_iter().collect(),
                names: names.into_iter().filter(|n| n.len() > 2).collect(),
                calls: calls.into_iter().collect(),
                size: node.size,
            });
        }
    }
}
