//! From the tree of one file to its [`Rusty`].
use super::hir::*;
use super::types::{self, Header, Parser};
use crate::unit::Name;
use sci_uast::{flag, Kind, NodeId, Op, Role, Sym, Tree};
use std::collections::{BTreeSet, HashMap};

struct Reader<'a> {
    tree: &'a Tree,
    source: &'a str,
    fn_of: &'a HashMap<NodeId, u32>,
    class_of: &'a HashMap<NodeId, u32>,
    /// Call site of each `Call`, and whether a body holds it already.
    sites: HashMap<NodeId, u32>,
    held: Vec<bool>,
    out: Rusty,
    body: Body,
    names: Vec<(Sym, u32)>,
    /// The pattern cannot fail: its names are variables, `N` too.
    binds: bool,
    /// `#[macro_use]` was just read.
    lends: bool,
    /// Module of the block being read.
    module: u32,
}

/// The calls: what is written in attributes and conditions of `cfg` is not one.
pub fn calls(tree: &Tree) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut id = 0;
    while (id as usize) < tree.nodes.len() {
        let node = tree.node(id);
        let is_cond = |n: &sci_uast::Node| n.kind == Kind::If && n.op == Op::Preproc;
        if node.kind == Kind::Decorator {
            id = tree.subtree(id).end;
            continue;
        }
        if is_cond(node) {
            if let Some(cond) = tree.child(id, Role::Cond) {
                id = tree.subtree(cond).end;
                continue;
            }
        }
        if node.kind == Kind::Call {
            found.push(id);
            let callee = tree.child(id, Role::Callee).map_or("", |c| tree.name(c));
            if node.is(flag::MACRO) && matches!(callee, "cfg" | "cfg_select") {
                id = tree.subtree(id).end;
                continue;
            }
        }
        id += 1;
    }
    found
}

pub fn read(
    tree: &Tree,
    source: &str,
    fn_of: &HashMap<NodeId, u32>,
    class_of: &HashMap<NodeId, u32>,
) -> Rusty {
    let sites: HashMap<_, _> = calls(tree).into_iter().zip(0..).collect();
    let mut r = Reader {
        tree,
        source,
        fn_of,
        class_of,
        held: vec![false; sites.len()],
        sites,
        out: Rusty::default(),
        body: Body::default(),
        names: Vec::new(),
        binds: false,
        lends: false,
        module: 0,
    };
    r.add_mod("".into(), NO, false);
    let top: Vec<_> = tree.children(0).collect();
    r.items(0, &top, true);
    // Calls in attributes and in what no body holds.
    let mut rest: Vec<_> = r
        .sites
        .iter()
        .filter(|s| !r.held[*s.1 as usize])
        .map(|s| *s.0)
        .collect();
    rest.sort_unstable();
    for id in rest {
        if !r.held[r.sites[&id] as usize] {
            r.constant(0, id);
        }
    }
    r.out
}

/// First words of the paths of a text: crates it may need.
pub fn outside(source: &str) -> Vec<Name> {
    let b = source.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut found = BTreeSet::new();
    let mut add = |s: &str| {
        if s.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') && !found.contains(s) {
            found.insert(s.to_owned());
        }
    };
    let mut i = 0;
    while let Some(at) = b[i..].windows(2).position(|w| w == b"::") {
        let at = i + at;
        let start = (0..at).rev().find(|j| !word(b[*j])).map_or(0, |j| j + 1);
        if start < at {
            add(&source[start..at]);
        } else {
            let end = (at + 2..b.len()).find(|j| !word(b[*j])).unwrap_or(b.len());
            add(&source[at + 2..end]);
        }
        i = at + 2;
    }
    for key in ["use ", "extern crate "] {
        for (at, _) in source.match_indices(key) {
            let from = at + key.len();
            let end = (from..b.len()).find(|j| !word(b[*j])).unwrap_or(b.len());
            add(&source[from..end]);
        }
    }
    found.into_iter().map(Name::from).collect()
}

fn clean(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// Is this `cfg` true on Linux, tests included? `None` when it depends.
fn cfg(p: &mut std::iter::Peekable<std::vec::IntoIter<types::Tok<'_>>>) -> Option<bool> {
    use types::Tok::*;
    let Some(Word(word)) = p.next() else {
        return None;
    };
    match (word, p.peek()) {
        ("not" | "all" | "any", Some(Sign("("))) => {
            p.next();
            let mut parts = Vec::new();
            while let Some(t) = p.peek() {
                match t {
                    Sign(")") => {
                        p.next();
                        break;
                    }
                    Sign(",") => {
                        p.next();
                    }
                    _ => parts.push(cfg(p)),
                }
            }
            match word {
                "not" => parts.first().copied().flatten().map(|b| !b),
                "all" if parts.contains(&Some(false)) => Some(false),
                "all" => parts.iter().all(|b| *b == Some(true)).then_some(true),
                _ if parts.contains(&Some(true)) => Some(true),
                _ => parts.iter().all(|b| *b == Some(false)).then_some(false),
            }
        }
        (_, Some(Sign("="))) => {
            p.next();
            p.next();
            None
        }
        ("unix" | "test" | "debug_assertions", _) => Some(true),
        ("windows" | "loom" | "miri" | "docsrs" | "doc" | "kani" | "fuzzing", _) => Some(false),
        _ => None,
    }
}

pub fn live(text: &str) -> bool {
    // `key = "value"` first: the lexer keeps no text of a string.
    let mut plain = text.replace(' ', "");
    for (key, ours) in [
        ("target_os", &["linux"][..]),
        ("target_family", &["unix"][..]),
        ("target_arch", &["x86_64"][..]),
        ("target_pointer_width", &["64"][..]),
        ("target_env", &["gnu"][..]),
        ("target_vendor", &["unknown"][..]),
    ] {
        while let Some(at) = plain.find(&format!("{key}=\"")) {
            let from = at + key.len() + 2;
            let Some(end) = plain[from..].find('"') else {
                break;
            };
            let yes = ours.contains(&&plain[from..from + end]);
            plain.replace_range(at..from + end + 1, if yes { "unix" } else { "windows" });
        }
    }
    let toks = types::tokens(&plain);
    let mut toks = toks.into_iter().peekable();
    cfg(&mut toks) != Some(false)
}

impl Reader<'_> {
    fn kind(&self, id: NodeId) -> Kind {
        self.tree.node(id).kind
    }

    fn slice(&self, id: NodeId) -> &str {
        let n = self.tree.node(id);
        self.source
            .get(n.start as usize..n.end as usize)
            .unwrap_or("")
    }

    fn name(&self, id: NodeId) -> Name {
        clean(self.tree.name(id)).into()
    }

    fn of(&self, id: NodeId, role: Role) -> Vec<NodeId> {
        self.tree.with_role(id, role).collect()
    }

    fn add_mod(&mut self, name: Name, parent: u32, block: bool) -> u32 {
        self.out.mods.push(Mod {
            name,
            parent,
            block,
            items: Vec::new(),
            uses: Vec::new(),
            calls: Vec::new(),
        });
        self.out.mods.len() as u32 - 1
    }

    /// Text of a declaration up to its body, attributes left out.
    fn header(&self, id: NodeId, words: &[&str]) -> Header {
        let node = self.tree.node(id);
        let from = self.after_attributes(id);
        let (upto, after) = match self.tree.child(id, Role::Body).map(|b| self.tree.node(b)) {
            // `struct A<T>(T) where …;`
            Some(b) if self.source.as_bytes().get(b.start as usize) == Some(&b'(') => {
                (b.start, b.end)
            }
            Some(b) => (b.start, node.end),
            None => (node.end, node.end),
        };
        let part = |a: u32, b: u32| self.source.get(a as usize..b as usize).unwrap_or("");
        let rest = part(after, node.end);
        if rest.trim_start().starts_with("where") {
            Parser::new(&format!("{} {rest}", part(from, upto))).header(words)
        } else {
            Parser::new(part(from, upto)).header(words)
        }
    }

    // Items.

    fn items(&mut self, module: u32, nodes: &[NodeId], alive: bool) {
        let mut file = None;
        for id in nodes {
            if self.kind(*id) == Kind::Decorator {
                if self.tree.name(*id) == "path" {
                    let text = self.slice(*id);
                    file = text.split('"').nth(1).map(Name::from);
                }
                self.lends |= self.tree.name(*id) == "macro_use";
                continue;
            }
            self.item(module, *id, alive, file.take());
            self.lends = false;
        }
    }

    fn is_item(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        match node.kind {
            Kind::Function => !node.is(flag::LAMBDA),
            Kind::Class | Kind::Import => true,
            Kind::Let => self.is_constant(id),
            _ => false,
        }
    }

    /// `macro_rules! name { … }`
    fn is_macro(&self, id: NodeId) -> bool {
        let text = self.source.get(self.after_attributes(id) as usize..);
        text.is_some_and(|t| {
            let t = t.trim_start();
            t.starts_with("macro_rules") || t.starts_with("macro ")
        })
    }

    /// No `cfg` says that this is for elsewhere.
    fn is_live(&self, id: NodeId) -> bool {
        !self.tree.with_role(id, Role::Decorator).any(|d| {
            self.tree.name(d) == "cfg" && {
                let text = self.slice(d);
                let inner = text.find('(').map_or("", |at| &text[at + 1..]);
                !live(inner)
            }
        })
    }

    /// Where a declaration starts, attributes left out.
    fn after_attributes(&self, id: NodeId) -> u32 {
        self.tree
            .with_role(id, Role::Decorator)
            .map(|d| self.tree.node(d))
            .filter(|d| self.source.as_bytes().get(d.start as usize) == Some(&b'#'))
            .last()
            .map_or(self.tree.node(id).start, |d| d.end)
    }

    fn is_constant(&self, id: NodeId) -> bool {
        let text = self.source.get(self.tree.node(id).start as usize..);
        !text.is_none_or(|t| t.starts_with("let") && !t.starts_with("let_"))
            && self.tree.node(id).role == Role::Child
    }

    fn item(&mut self, module: u32, id: NodeId, alive: bool, file: Option<Name>) {
        let tree = self.tree;
        let node = *tree.node(id);
        let public = !node.is(flag::PRIVATE);
        let alive = alive && self.is_live(id);
        let push = |r: &mut Self, name: Name, what: What| {
            r.out.mods[module as usize].items.push(Item {
                name,
                public,
                live: alive,
                what,
            });
        };
        match node.kind {
            Kind::Function if self.is_macro(id) => {
                if let Some(body) = tree.child(id, Role::Body) {
                    self.constant(module, body);
                }
                let rules = self.rules(id);
                push(self, self.name(id), What::Macro(self.fn_of[&id], rules));
            }
            Kind::Function => {
                let f = self.func(module, id);
                push(self, self.name(id), What::Fn(f));
            }
            Kind::Class if node.op == Op::Namespace => {
                let inside: Vec<_> = tree
                    .child(id, Role::Body)
                    .map(|b| tree.children(b).collect())
                    .unwrap_or_default();
                // `extern "C" { … }` declares around itself.
                if self.tree.name(id).starts_with("extern") {
                    return self.items(module, &inside, alive);
                }
                let inner = self.add_mod(self.name(id), module, false);
                push(self, self.name(id), What::Mod(inner));
                self.items(inner, &inside, alive);
            }
            Kind::Class => {
                let what = match node.op {
                    Op::Impl => self.implementation(module, id),
                    Op::Trait => self.a_trait(module, id),
                    _ => self.data(module, id),
                };
                push(self, self.name(id), what);
            }
            Kind::Let => {
                let Some(target) = tree.child(id, Role::Target) else {
                    return;
                };
                let name = self.name(target);
                let what = self.constant_or_alias(module, id);
                push(self, name, what);
            }
            Kind::Import => {
                let mut base = Path::dotted(tree.name(id));
                let text = self.source.get(self.after_attributes(id) as usize..);
                base.global = text
                    .and_then(|t| t.split_once("use"))
                    .is_some_and(|(_, t)| t.trim_start().starts_with("::"));
                let names: Vec<_> = tree.children(id).collect();
                if tree.name(id) == "self" && self.slice(id).contains("mod ") {
                    for n in names {
                        push(self, self.name(n), What::File(file.clone()));
                    }
                    return;
                }
                let add = |r: &mut Self, path: Path, name: Name| {
                    r.out.mods[module as usize].uses.push(Use {
                        path,
                        name,
                        public,
                        live: alive,
                    });
                };
                if self.lends {
                    add(self, base.clone(), "#".into());
                }
                if names.iter().all(|n| self.kind(*n) != Kind::ImportName) {
                    let last = clean(base.last()).into();
                    add(self, base.clone(), last);
                }
                for n in names {
                    if self.kind(n) != Kind::ImportName {
                        continue;
                    }
                    let what = self.name(n);
                    let alias = tree.child(n, Role::Target).map(|t| self.name(t));
                    let mut path = base.clone();
                    for s in &mut path.segs {
                        s.name = clean(&s.name).into();
                    }
                    if !matches!(&*what, "" | "*") {
                        path.segs.push(Seg {
                            name: what.clone(),
                            ..Seg::default()
                        });
                    }
                    let name = alias.unwrap_or_else(|| {
                        if what.is_empty() {
                            path.last().into()
                        } else {
                            what
                        }
                    });
                    add(self, path, name);
                }
            }
            Kind::If => {
                // `cfg_if!`
                let cond = tree.child(id, Role::Cond).map_or("", |c| self.slice(c));
                let yes = live(cond);
                let no = live(&format!("not({cond})"));
                for (role, open) in [(Role::Then, yes), (Role::Else, no)] {
                    for branch in self.of(id, role) {
                        if self.kind(branch) == Kind::Block {
                            let inside: Vec<_> = tree.children(branch).collect();
                            self.items(module, &inside, alive && open);
                        } else {
                            self.item(module, branch, alive && open, None);
                        }
                    }
                }
            }
            Kind::Call => {
                let blocks: Vec<_> = tree
                    .with_role(id, Role::Arg)
                    .filter(|a| self.kind(*a) == Kind::Block)
                    .collect();
                let callee = tree.child(id, Role::Callee).map_or("", |c| tree.name(c));
                if callee == "include" {
                    let text = self.slice(id);
                    if let Some(p) = text.split('"').nth(1).filter(|_| !text.contains("concat!")) {
                        let what = What::Include(p.into());
                        push(self, "".into(), what);
                    }
                }
                if let Some(i) = self.invoked(id).filter(|_| alive) {
                    self.out.mods[module as usize].calls.push(i);
                }
                let start = self.out.mods[module as usize].items.len();
                for block in &blocks {
                    let inside: Vec<_> = tree
                        .children(*block)
                        .filter(|c| self.is_item(*c) || self.kind(*c) == Kind::Call)
                        .collect();
                    self.items(module, &inside, alive);
                }
                if callee == "thread_local" {
                    for item in &mut self.out.mods[module as usize].items[start..] {
                        if let What::Const(ty, _) = &mut item.what {
                            let mut key = Path::dotted("std.thread.LocalKey");
                            key.global = true;
                            key.segs[2].args = vec![std::mem::replace(ty, Written::Any)];
                            *ty = Written::Path(Box::new(key));
                        }
                    }
                }
                // The call itself, and arguments that are not items.
                let Some(site) = self.site(id) else { return };
                self.begin(module);
                let path = self.callee_path(id);
                let args: Vec<_> = tree
                    .with_role(id, Role::Arg)
                    .filter(|a| !blocks.contains(a))
                    .collect();
                let args = args.into_iter().map(|a| self.expr(a)).collect();
                let root = self.add(Expr::Macro(site, path, args));
                self.end(root);
            }
            Kind::Block => {
                let inside: Vec<_> = tree.children(id).collect();
                self.items(module, &inside, alive);
            }
            _ => {
                self.constant(module, id);
            }
        }
    }

    fn rules(&self, id: NodeId) -> Rules {
        let node = self.tree.node(id);
        let text = self.source.get(..node.end as usize).unwrap_or("");
        let from = self.after_attributes(id) as usize;
        let from = from + text[from..].find(['(', '{', '[']).unwrap_or(0);
        let (mut fns, mut classes) = (Vec::new(), Vec::new());
        for i in self.tree.subtree(id).skip(1) {
            let n = self.tree.node(i);
            if let Some(d) = self.fn_of.get(&i).filter(|_| !n.is(flag::LAMBDA)) {
                fns.push((n.start, n.end, *d));
            } else if let Some(d) = self.class_of.get(&i) {
                classes.push((n.start, n.end, *d));
            }
        }
        Rules {
            text: text[from..].into(),
            at: from as u32,
            fns,
            classes,
        }
    }

    /// `m!(…)`, where declarations stand.
    fn invoked(&self, id: NodeId) -> Option<Invoke> {
        if !self.tree.node(id).is(flag::MACRO) {
            return None;
        }
        let text = self.slice(id);
        let at = text.find('!')?;
        let inside = text[at + 1..]
            .trim_start()
            .trim_end_matches([';', ' ', '\n']);
        Some(Invoke {
            path: types::path(&text[..at]),
            text: inside.get(1..inside.len().checked_sub(1)?)?.into(),
        })
    }

    fn constant_or_alias(&mut self, module: u32, id: NodeId) -> What {
        let tree = self.tree;
        let value = tree.child(id, Role::Value);
        if value.is_some_and(|v| self.kind(v) == Kind::Type)
            || value.is_none() && self.source[tree.node(id).start as usize..].contains("type ")
        {
            let h = self.header(id, &["type"]);
            if let Some(v) = h.value {
                return What::Alias(h.generics, v);
            }
        }
        let (ty, body) = self.typed_constant(module, id);
        What::Const(ty, body)
    }

    fn typed_constant(&mut self, module: u32, id: NodeId) -> (Written, u32) {
        let ty = self.tree.child(id, Role::Type);
        let ty = ty.map_or(Written::Any, |t| types::ty(self.slice(t)));
        let value = self.tree.child(id, Role::Value);
        let body = value.map_or(NO, |v| self.constant(module, v));
        (ty, body)
    }

    fn func(&mut self, module: u32, id: NodeId) -> Func {
        let tree = self.tree;
        let h = self.header(id, &["fn"]);
        let mut body = NO;
        if let Some(block) = tree.child(id, Role::Body) {
            self.begin(module);
            for p in self.of(id, Role::Param) {
                let pat = self.param(p);
                self.body.params.push(pat);
            }
            let root = self.expr(block);
            body = self.end(root);
        }
        Func {
            name: self.name(id),
            decl: self.fn_of[&id],
            generics: h.generics,
            params: h.params,
            method: h.method,
            ret: h.ret.unwrap_or(Written::Tuple(vec![])),
            is_async: tree.node(id).is(flag::ASYNC),
            body,
        }
    }

    fn data(&mut self, module: u32, id: NodeId) -> What {
        let tree = self.tree;
        let node = tree.node(id);
        let h = self.header(id, &["struct", "enum", "union"]);
        let is_enum = node.op == Op::Enum;
        let mut variants = Vec::new();
        let members: Vec<_> = tree
            .child(id, Role::Body)
            .map(|b| tree.children(b).collect())
            .unwrap_or_default();
        if is_enum {
            for m in members {
                if self.kind(m) == Kind::Class {
                    let (fields, tuple) = self.fields(m);
                    variants.push(Variant {
                        name: self.name(m),
                        decl: self.class_of[&m],
                        fields,
                        tuple,
                    });
                } else if let Some(target) = tree.child(m, Role::Target) {
                    if let Some(v) = tree.child(m, Role::Value) {
                        self.constant(module, v);
                    }
                    variants.push(Variant {
                        name: self.name(target),
                        decl: NO,
                        fields: Vec::new(),
                        tuple: false,
                    });
                }
            }
        } else {
            let (fields, tuple) = self.fields(id);
            variants.push(Variant {
                name: self.name(id),
                decl: self.class_of[&id],
                fields,
                tuple,
            });
        }
        let mut derives = Vec::new();
        for d in self.of(id, Role::Decorator) {
            if tree.name(d) == "derive" {
                for a in self.of(d, Role::Arg) {
                    derives.push(types::path(self.slice(a)));
                }
            }
        }
        What::Data(Data {
            name: self.name(id),
            decl: self.class_of[&id],
            generics: h.generics,
            is_enum,
            variants,
            derives,
        })
    }

    fn fields(&self, id: NodeId) -> (Vec<(Name, Written)>, bool) {
        let Some(body) = self.tree.child(id, Role::Body) else {
            return (Vec::new(), false);
        };
        let tuple = self.slice(body).starts_with('(');
        let fields = self
            .tree
            .children(body)
            .filter_map(|m| {
                let target = self.tree.child(m, Role::Target)?;
                let ty = self.tree.child(m, Role::Type)?;
                Some((self.name(target), types::ty(self.slice(ty))))
            })
            .collect();
        (fields, tuple)
    }

    #[allow(clippy::type_complexity)]
    fn members(
        &mut self,
        module: u32,
        id: NodeId,
    ) -> (Vec<Assoc>, Vec<(Name, Written, u32)>, Vec<Func>) {
        let (mut types, mut consts, mut fns) = (Vec::new(), Vec::new(), Vec::new());
        let mut members: Vec<NodeId> = self
            .tree
            .child(id, Role::Body)
            .map(|b| self.tree.children(b).collect())
            .unwrap_or_default();
        members.reverse();
        let mut elsewhere = Vec::new();
        while let Some(m) = members.pop() {
            match self.kind(m) {
                Kind::Function if self.is_macro(m) => {}
                Kind::Function if self.is_live(m) => fns.push(self.func(module, m)),
                Kind::Function => elsewhere.push(self.func(module, m)),
                Kind::Let => {
                    let Some(target) = self.tree.child(m, Role::Target) else {
                        continue;
                    };
                    let name = self.name(target);
                    let h = self.header(m, &["type", "const"]);
                    let value = self.tree.child(m, Role::Value);
                    let text = self.slice(m);
                    let is_type = value.is_some_and(|v| self.kind(v) == Kind::Type)
                        || types::tokens(text).contains(&types::Tok::Word("type"));
                    if is_type {
                        types.push(Assoc {
                            name,
                            bounds: h.bounds,
                            value: h.value,
                        });
                    } else {
                        let (ty, body) = self.typed_constant(module, m);
                        consts.push((name, ty, body));
                    }
                }
                // A macro around members, `cfg_if!`.
                Kind::Call | Kind::Block | Kind::If => {
                    let inside: Vec<_> = self
                        .tree
                        .children(m)
                        .filter(|c| {
                            matches!(self.kind(*c), Kind::Block | Kind::Function | Kind::Let)
                                && !self.tree.node(*c).is(flag::LAMBDA)
                        })
                        .collect();
                    members.extend(inside.into_iter().rev());
                }
                _ => {}
            }
        }
        // The one that is compiled here comes first.
        fns.append(&mut elsewhere);
        (types, consts, fns)
    }

    fn a_trait(&mut self, module: u32, id: NodeId) -> What {
        let h = self.header(id, &["trait"]);
        let (types, consts, fns) = self.members(module, id);
        What::Trait(Trait {
            decl: self.class_of[&id],
            generics: h.generics,
            supers: h.bounds,
            types,
            consts,
            fns,
        })
    }

    fn implementation(&mut self, module: u32, id: NodeId) -> What {
        let h = self.header(id, &["impl"]);
        let (types, consts, fns) = self.members(module, id);
        let inside = self.tree.child(id, Role::Body);
        let inside = inside.into_iter().flat_map(|b| self.tree.children(b));
        let calls = inside.filter_map(|c| self.invoked(c)).collect();
        What::Impl(Impl {
            decl: self.class_of[&id],
            generics: h.generics,
            of: h.of,
            target: h.target.unwrap_or(Written::Any),
            types,
            consts,
            fns,
            calls,
        })
    }

    // Bodies.

    fn begin(&mut self, module: u32) {
        debug_assert!(self.body.exprs.is_empty());
        self.body.module = module;
        self.module = module;
    }

    fn end(&mut self, root: ExprId) -> u32 {
        self.body.root = root;
        self.names.clear();
        self.out.bodies.push(std::mem::take(&mut self.body));
        self.out.bodies.len() as u32 - 1
    }

    /// A body of its own for one expression.
    fn constant(&mut self, module: u32, id: NodeId) -> u32 {
        self.begin(module);
        let root = self.expr(id);
        self.end(root)
    }

    fn add(&mut self, e: Expr) -> ExprId {
        self.body.exprs.push(e);
        self.body.exprs.len() as u32 - 1
    }

    fn add_pat(&mut self, p: Pat) -> PatId {
        self.body.pats.push(p);
        self.body.pats.len() as u32 - 1
    }

    /// `None` for what is inside a `cfg!(…)`: see [`calls`].
    fn site(&mut self, id: NodeId) -> Option<u32> {
        let site = *self.sites.get(&id)?;
        self.held[site as usize] = true;
        Some(site)
    }

    fn param(&mut self, id: NodeId) -> PatId {
        if let Some(p) = self.tree.child(id, Role::Pattern) {
            self.binds = true;
            let p = self.pattern(p);
            self.binds = false;
            return p;
        }
        let sym = self.tree.node(id).sym;
        let name = self.tree.name(id);
        if name.is_empty() || name == "_" {
            return self.add_pat(Pat::Any);
        }
        let local = self.local(sym);
        self.names.push((sym, local));
        self.add_pat(Pat::Bind(local, false, None))
    }

    fn local(&mut self, _: Sym) -> u32 {
        self.body.locals += 1;
        self.body.locals - 1
    }

    fn opt(&mut self, id: NodeId, role: Role) -> Option<ExprId> {
        self.tree.child(id, role).map(|c| self.expr(c))
    }

    fn need(&mut self, id: NodeId, role: Role) -> ExprId {
        self.opt(id, role)
            .unwrap_or_else(|| self.add(Expr::Opaque(vec![])))
    }

    fn many(&mut self, ids: Vec<NodeId>) -> Vec<ExprId> {
        ids.into_iter().map(|c| self.expr(c)).collect()
    }

    fn expr(&mut self, id: NodeId) -> ExprId {
        stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
            let depth = self.names.len();
            // A condition keeps what it binds, its owner lets go of it.
            let keeps = matches!(self.kind(id), Kind::Let | Kind::Binary);
            let e = self.build(id);
            if !keeps {
                self.names.truncate(depth);
            }
            e
        })
    }

    fn lookup(&self, sym: Sym) -> Option<u32> {
        self.names.iter().rev().find(|n| n.0 == sym).map(|n| n.1)
    }

    fn this(&self) -> Option<u32> {
        self.names
            .iter()
            .rev()
            .find(|n| self.tree.text(n.0) == "self")
            .map(|n| n.1)
    }

    /// Is this `Member` written with `::`?
    fn is_path(&self, id: NodeId) -> bool {
        let Some(object) = self.tree.child(id, Role::Object) else {
            return true;
        };
        if self.kind(object) == Kind::Type {
            return true;
        }
        let from = self.tree.node(object).end as usize;
        let rest = self.source.get(from..).unwrap_or("");
        let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ')');
        rest.starts_with("::")
    }

    fn callee_path(&self, id: NodeId) -> Path {
        match self.tree.child(id, Role::Callee) {
            Some(c) => {
                let mut path = types::path(self.slice(c));
                if path.segs.is_empty() {
                    path = Path::name(self.tree.name(c));
                }
                path
            }
            None => Path::default(),
        }
    }

    fn turbofish(&self, id: NodeId) -> Vec<Written> {
        self.tree
            .with_role(id, Role::Type)
            .map(|t| types::ty(self.slice(t)))
            .collect()
    }

    fn call(&mut self, id: NodeId) -> ExprId {
        let tree = self.tree;
        let Some(site) = self.site(id) else { return self.add(Expr::Opaque(vec![])) };
        let args = self.of(id, Role::Arg);
        if tree.node(id).is(flag::MACRO) {
            let path = self.callee_path(id);
            let args = self.many(args);
            return self.add(Expr::Macro(site, path, args));
        }
        let given = self.turbofish(id);
        let Some(callee) = tree.child(id, Role::Callee) else {
            let args = self.many(args);
            return self.add(Expr::Opaque(args));
        };
        // `(self.f)(x)` calls a field, `self.f(x)` a method.
        let apart = tree.node(callee).start > tree.node(id).start;
        if self.kind(callee) == Kind::Member && !self.is_path(callee) && !apart {
            let on = self.need(callee, Role::Object);
            let name = self.name(callee);
            let args = self.many(args);
            return self.add(Expr::Method(site, on, name, given, args));
        }
        let f = self.expr(callee);
        if !given.is_empty() {
            if let Expr::Path(p) = &mut self.body.exprs[f as usize] {
                if let Some(last) = p.segs.last_mut() {
                    last.args = given;
                }
            }
        }
        let args = self.many(args);
        self.add(Expr::Call(site, f, args))
    }

    /// A list written with `vec!`: the node may start at the bracket.
    fn is_vec(&self, id: NodeId) -> bool {
        let before = self.source.get(..self.tree.node(id).start as usize);
        self.starts(id, "vec") || before.is_some_and(|b| b.trim_end().ends_with("vec!"))
    }

    fn starts(&self, id: NodeId, with: &str) -> bool {
        self.slice(id).starts_with(with)
    }

    fn build(&mut self, id: NodeId) -> ExprId {
        let tree = self.tree;
        let node = *tree.node(id);
        let e = match node.kind {
            Kind::Name => match self.lookup(node.sym) {
                Some(l) => Expr::Local(l),
                None if tree.name(id) == "self" => {
                    self.this().map_or(Expr::Opaque(vec![]), Expr::Local)
                }
                None => Expr::Path(Path::name(clean(tree.name(id)))),
            },
            Kind::This => self.this().map_or(Expr::Opaque(vec![]), Expr::Local),
            Kind::Literal => match literal(node.op, tree.text(node.sym)) {
                Some(l) => Expr::Lit(l),
                None => Expr::Opaque(vec![]),
            },
            Kind::Member if self.is_path(id) => {
                let path = types::path(self.slice(id));
                if path.segs.is_empty() {
                    Expr::Path(Path::name(tree.name(id)))
                } else {
                    Expr::Path(path)
                }
            }
            Kind::Member => {
                let on = self.need(id, Role::Object);
                Expr::Field(on, self.name(id))
            }
            Kind::Call if self.sites.contains_key(&id) => return self.call(id),
            Kind::Index => {
                let on = self.need(id, Role::Object);
                let at = self.need(id, Role::Index);
                Expr::Index(on, at)
            }
            Kind::Range | Kind::Slice => {
                let lo = self.opt(id, Role::Lo);
                let hi = self.opt(id, Role::Hi);
                Expr::Range(node.is(flag::INCLUSIVE), lo, hi)
            }
            Kind::Binary => {
                let left_node = tree.child(id, Role::Left);
                let repeat = node.op == Op::Mul
                    && left_node.is_some_and(|l| self.kind(l) == Kind::List)
                    && (self.starts(id, "[") || self.is_vec(id));
                if repeat {
                    let items: Vec<_> = tree.children(left_node.expect("a list")).collect();
                    let item = match items.first() {
                        Some(i) => self.expr(*i),
                        None => self.add(Expr::Opaque(vec![])),
                    };
                    let count = self.need(id, Role::Right);
                    Expr::Repeat(self.is_vec(id), item, count)
                } else {
                    let left = self.need(id, Role::Left);
                    let right = self.need(id, Role::Right);
                    match node.op {
                        Op::And | Op::Or => Expr::Logic(left, right),
                        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                            Expr::Compare(left, right)
                        }
                        op => match operator(op) {
                            Some(op) => Expr::Op(op, left, right),
                            None => Expr::Opaque(vec![left, right]),
                        },
                    }
                }
            }
            Kind::Unary => {
                let value = self.need(id, Role::Value);
                match node.op {
                    Op::Ref => Expr::Ref(false, value),
                    Op::RefMut => Expr::Ref(true, value),
                    Op::Deref => Expr::Deref(value),
                    Op::Not => Expr::Not(value),
                    Op::Neg => Expr::Neg(value),
                    Op::Try => Expr::Try(value),
                    Op::Await => Expr::Await(value),
                    _ => Expr::Opaque(vec![value]),
                }
            }
            Kind::List => {
                let items = self.many(tree.children(id).collect());
                if self.is_vec(id) {
                    Expr::Vec(items)
                } else if self.starts(id, "[") {
                    Expr::Array(items)
                } else {
                    Expr::Opaque(items)
                }
            }
            Kind::Tuple => Expr::Tuple(self.many(tree.children(id).collect())),
            Kind::Composite => {
                let path = tree
                    .child(id, Role::Type)
                    .map_or(Path::default(), |t| types::path(self.slice(t)));
                let (mut fields, mut base) = (Vec::new(), None);
                for c in tree.children(id) {
                    match self.kind(c) {
                        Kind::Entry => {
                            let value = self.need(c, Role::Value);
                            let name = match tree.child(c, Role::Key) {
                                Some(k) if tree.node(c).sym == sci_uast::NONE => self.name(k),
                                _ => self.name(c),
                            };
                            fields.push((name, value));
                        }
                        Kind::Spread => base = self.opt(c, Role::Value),
                        Kind::Type => {}
                        _ => {
                            let value = self.expr(c);
                            fields.push((fields.len().to_string().into(), value));
                        }
                    }
                }
                Expr::Struct(path, fields, base)
            }
            Kind::Cast => {
                let value = self.need(id, Role::Value);
                let ty = tree.child(id, Role::Type);
                Expr::Cast(value, ty.map_or(Written::Any, |t| types::ty(self.slice(t))))
            }
            Kind::If if node.op == Op::Preproc => {
                let mut parts = Vec::new();
                for role in [Role::Then, Role::Else] {
                    parts.extend(self.opt(id, role));
                }
                Expr::Opaque(parts)
            }
            Kind::If => {
                let start = self.names.len();
                let cond = self.need(id, Role::Cond);
                let then = self.need(id, Role::Then);
                // The `else` does not see what the condition bound.
                self.names.truncate(start);
                let other = self.opt(id, Role::Else);
                Expr::If(cond, then, other)
            }
            Kind::Let => {
                let value = self.need(id, Role::Value);
                let pat = self.targets(id);
                Expr::Let(pat, value)
            }
            Kind::Switch => return self.switch(id),
            Kind::Label => {
                let label = Some(self.name(id));
                let Some(body) = tree.child(id, Role::Body) else {
                    return self.add(Expr::Opaque(vec![]));
                };
                let e = self.expr(body);
                match &mut self.body.exprs[e as usize] {
                    Expr::Loop(_, l) | Expr::While(_, _, l) | Expr::For(_, _, _, l) => *l = label,
                    Expr::Block { label: l, .. } => *l = label,
                    _ => {}
                }
                return e;
            }
            Kind::Loop => match node.op {
                Op::While => {
                    let cond = self.need(id, Role::Cond);
                    let body = self.need(id, Role::Body);
                    Expr::While(cond, body, None)
                }
                Op::ForEach => {
                    let iter = self.need(id, Role::Iter);
                    let pat = self.targets(id);
                    let body = self.need(id, Role::Body);
                    Expr::For(pat, iter, body, None)
                }
                _ => {
                    let body = self.need(id, Role::Body);
                    Expr::Loop(body, None)
                }
            },
            Kind::Block => return self.block(id),
            Kind::With => {
                let items = self.of(id, Role::Item);
                for i in items {
                    self.expr(i);
                }
                let body = self.need(id, Role::Body);
                if node.op == Op::Async {
                    Expr::Async(body)
                } else {
                    return body;
                }
            }
            Kind::Function if node.is(flag::LAMBDA) => {
                let depth = self.names.len();
                let mut params = Vec::new();
                for p in self.of(id, Role::Param) {
                    let ty = tree.child(p, Role::Type);
                    let ty = ty.map_or(Written::Any, |t| types::ty(self.slice(t)));
                    let pat = self.param(p);
                    params.push((pat, ty));
                }
                let ret = tree.child(id, Role::Type);
                let ret = ret.map_or(Written::Any, |t| types::ty(self.slice(t)));
                let body = self.need(id, Role::Body);
                self.names.truncate(depth);
                Expr::Closure {
                    decl: self.fn_of[&id],
                    params,
                    ret,
                    body,
                    is_async: node.is(flag::ASYNC),
                }
            }
            Kind::Assign => {
                let on = self.need(id, Role::Target);
                let targets = self.of(id, Role::Target);
                let on = if targets.len() > 1 {
                    let mut parts = vec![on];
                    parts.extend(self.many(targets[1..].to_vec()));
                    self.add(Expr::Tuple(parts))
                } else {
                    on
                };
                let value = self.need(id, Role::Value);
                match operator(node.op) {
                    Some(op) => Expr::AssignOp(op, on, value),
                    None => Expr::Assign(on, value),
                }
            }
            Kind::Return => Expr::Return(self.opt(id, Role::Value)),
            Kind::Break => {
                let value = self.opt(id, Role::Value);
                let label = tree.name(id);
                Expr::Break((!label.is_empty()).then(|| label.into()), value)
            }
            Kind::Continue => Expr::Never,
            Kind::Assert => {
                let parts = self.many(tree.children(id).collect());
                Expr::Block {
                    module: NO,
                    stmts: parts.into_iter().map(Stmt::Expr).collect(),
                    tail: None,
                    label: None,
                }
            }
            // Items where an expression stands: read, and forgotten.
            _ if self.is_item(id) => return self.wrapped(&[id], id),
            Kind::NamedArg | Kind::Entry | Kind::Item => {
                let Some(key) = tree
                    .child(id, Role::Key)
                    .filter(|k| self.kind(*k) != Kind::Name)
                else {
                    return self.need(id, Role::Value);
                };
                // `f(a) => b`, given to a macro.
                let key = self.expr(key);
                let value = self.need(id, Role::Value);
                Expr::Block {
                    module: NO,
                    stmts: vec![Stmt::Expr(key)],
                    tail: Some(value),
                    label: None,
                }
            }
            Kind::Type | Kind::Unread => Expr::Opaque(vec![]),
            _ => Expr::Opaque(self.many(tree.children(id).collect())),
        };
        self.add(e)
    }

    fn switch(&mut self, id: NodeId) -> ExprId {
        let tree = self.tree;
        let subject = self.opt(id, Role::Subject);
        let mut arms = Vec::new();
        for c in self.of(id, Role::Case) {
            let depth = self.names.len();
            let patterns = self.of(c, Role::Pattern);
            if subject.is_none() {
                // `select! { x = f() => … }`: what a future gives.
                let mut stmts = Vec::new();
                for p in patterns {
                    if self.kind(p) == Kind::Let {
                        let value = self.need(p, Role::Value);
                        let value = self.add(Expr::Await(value));
                        let pat = self.targets(p);
                        stmts.push(Stmt::Let(pat, None, Some(value)));
                    } else {
                        let e = self.expr(p);
                        stmts.push(Stmt::Expr(e));
                    }
                }
                if let Some(guard) = self.opt(c, Role::Guard) {
                    stmts.push(Stmt::Expr(guard));
                }
                let tail = self.opt(c, Role::Body);
                let e = self.add(Expr::Block {
                    module: NO,
                    stmts,
                    tail,
                    label: None,
                });
                let pat = self.add_pat(Pat::Any);
                arms.push(Arm {
                    pat,
                    guard: None,
                    body: e,
                });
                self.names.truncate(depth);
                continue;
            }
            let pat = if patterns.len() == 1 {
                self.pattern(patterns[0])
            } else {
                self.either(&patterns)
            };
            let guard = tree.child(c, Role::Guard).map(|g| self.build(g));
            let body = self.need(c, Role::Body);
            arms.push(Arm { pat, guard, body });
            self.names.truncate(depth);
        }
        let subject = subject.unwrap_or_else(|| self.add(Expr::Opaque(vec![])));
        self.add(Expr::Match(subject, arms))
    }

    /// Is the statement `id` the value of its block?
    fn is_tail(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        if matches!(node.kind, Kind::Return | Kind::Break | Kind::Continue) {
            return true;
        }
        let mut rest = self.source.get(node.end as usize..).unwrap_or("");
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ')');
            if let Some(line) = rest.strip_prefix("//") {
                rest = line.find('\n').map_or("", |e| &line[e..]);
            } else if let Some(more) = rest.strip_prefix("/*") {
                rest = more.find("*/").map_or("", |e| &more[e + 2..]);
            } else {
                return !rest.starts_with(';');
            }
        }
    }

    fn block(&mut self, id: NodeId) -> ExprId {
        let kids: Vec<_> = self.tree.children(id).collect();
        self.wrapped(&kids, id)
    }

    fn wrapped(&mut self, kids: &[NodeId], id: NodeId) -> ExprId {
        let depth = self.names.len();
        let outer = self.module;
        let mut module = NO;
        let items: Vec<NodeId> = kids
            .iter()
            .copied()
            .filter(|k| self.is_item(*k) || self.holds_items(*k))
            .collect();
        if !items.is_empty() {
            module = self.add_mod("".into(), outer, true);
            // Items do not see the variables around them.
            let body = std::mem::take(&mut self.body);
            let home = body.module;
            let names = std::mem::take(&mut self.names);
            let real: Vec<_> = items.iter().copied().filter(|k| self.is_item(*k)).collect();
            self.items(module, &real, true);
            for k in &items {
                if !self.is_item(*k) {
                    self.item(module, *k, true, None);
                }
            }
            self.body = body;
            self.names = names;
            self.module = module;
            self.body.module = home;
        }
        let (mut stmts, mut tail) = (Vec::new(), None);
        let last = kids.last().copied();
        for k in kids.iter().copied() {
            if items.contains(&k) || self.kind(k) == Kind::Decorator && k != id {
                continue;
            }
            let node = *self.tree.node(k);
            match node.kind {
                Kind::Let => {
                    let value = self.opt(k, Role::Value);
                    let ty = self.tree.child(k, Role::Type);
                    let ty = ty.map(|t| types::ty(self.slice(t)));
                    self.binds = true;
                    let pat = self.targets(k);
                    self.binds = false;
                    stmts.push(Stmt::Let(pat, ty, value));
                }
                Kind::If if self.starts(k, "let") && self.let_else(k, &mut stmts) => {}
                _ => {
                    let here = self.names.len();
                    let e = self.expr(k);
                    self.names.truncate(here);
                    if last == Some(k) && self.is_tail(k) {
                        tail = Some(e);
                    } else {
                        stmts.push(Stmt::Expr(e));
                    }
                }
            }
        }
        self.names.truncate(depth);
        self.module = outer;
        self.add(Expr::Block {
            module,
            stmts,
            tail,
            label: None,
        })
    }

    /// `thread_local! { static … }` inside a function.
    fn holds_items(&self, id: NodeId) -> bool {
        self.kind(id) == Kind::Call
            && self.tree.node(id).is(flag::MACRO)
            && self.tree.with_role(id, Role::Arg).any(|a| {
                self.kind(a) == Kind::Block && self.tree.children(a).any(|c| self.is_item(c))
            })
    }

    /// `let P = e else { … };`
    fn let_else(&mut self, id: NodeId, stmts: &mut Vec<Stmt>) -> bool {
        let tree = self.tree;
        let bound = tree
            .child(id, Role::Cond)
            .and_then(|c| tree.child(c, Role::Value))
            .filter(|l| self.kind(*l) == Kind::Let);
        let Some(bound) = bound else {
            return false;
        };
        let value = self.opt(bound, Role::Value);
        let other = self.need(id, Role::Then);
        let ty = tree.child(bound, Role::Type);
        let ty = ty.map(|t| types::ty(self.slice(t)));
        let pat = self.targets(bound);
        stmts.push(Stmt::Let(pat, ty, value));
        stmts.push(Stmt::Expr(other));
        true
    }

    // Patterns.

    /// Several targets are the parts of a tuple.
    fn targets(&mut self, id: NodeId) -> PatId {
        let targets = self.of(id, Role::Target);
        match targets.as_slice() {
            [one] => self.pattern(*one),
            [] => self.add_pat(Pat::Any),
            many => {
                let mut found = Vec::new();
                let (before, after) = self.parts(many, &mut found);
                self.names.extend(found);
                self.add_pat(Pat::Tuple(before, after))
            }
        }
    }

    fn pattern(&mut self, id: NodeId) -> PatId {
        let mut found = Vec::new();
        let pat = self.pat(id, &mut found);
        self.names.extend(found);
        pat
    }

    fn either(&mut self, ids: &[NodeId]) -> PatId {
        let mut found = Vec::new();
        let parts = ids.iter().map(|p| self.pat(*p, &mut found)).collect();
        self.names.extend(found);
        self.add_pat(Pat::Or(parts))
    }

    fn parts(
        &mut self,
        ids: &[NodeId],
        found: &mut Vec<(Sym, u32)>,
    ) -> (Vec<PatId>, Option<Vec<PatId>>) {
        let (mut before, mut after) = (Vec::new(), None);
        for id in ids {
            if self.kind(*id) == Kind::Spread {
                after = Some(Vec::new());
                continue;
            }
            let p = self.pat(*id, found);
            after.as_mut().unwrap_or(&mut before).push(p);
        }
        (before, after)
    }

    fn bind(
        &mut self,
        sym: Sym,
        by_ref: bool,
        sub: Option<PatId>,
        found: &mut Vec<(Sym, u32)>,
    ) -> Pat {
        // The branches of `A(x) | B(x)` bind one variable.
        let local = match found.iter().find(|f| f.0 == sym) {
            Some(f) => f.1,
            None => {
                let l = self.local(sym);
                found.push((sym, l));
                l
            }
        };
        Pat::Bind(local, by_ref, sub)
    }

    fn pat(&mut self, id: NodeId, found: &mut Vec<(Sym, u32)>) -> PatId {
        let tree = self.tree;
        let node = *tree.node(id);
        let p = match node.kind {
            Kind::Name => {
                let name = tree.name(id);
                if name == "_" {
                    Pat::Any
                } else if name.starts_with(char::is_uppercase) && !self.binds {
                    // A constant or a variant; nobody names a variable so.
                    Pat::Path(Path::name(name))
                } else {
                    self.bind(node.sym, false, None, found)
                }
            }
            Kind::Member => Pat::Path(types::path(self.slice(id))),
            Kind::Composite => {
                let path = tree
                    .child(id, Role::Type)
                    .map_or(Path::default(), |t| types::path(self.slice(t)));
                let kids: Vec<_> = tree
                    .children(id)
                    .filter(|c| tree.node(*c).role != Role::Type)
                    .collect();
                if self.slice(id).ends_with('}') {
                    let mut fields = Vec::new();
                    for k in kids {
                        if self.kind(k) != Kind::Entry {
                            continue;
                        }
                        let Some(value) = tree.child(k, Role::Value) else {
                            continue;
                        };
                        let name = match tree.child(k, Role::Key) {
                            Some(key) if tree.node(k).sym == sci_uast::NONE => self.name(key),
                            _ => self.name(k),
                        };
                        let p = self.pat(value, found);
                        fields.push((name, p));
                    }
                    Pat::Struct(path, fields)
                } else {
                    let (before, after) = self.parts(&kids, found);
                    Pat::TupleStruct(path, before, after)
                }
            }
            Kind::Unary if matches!(node.op, Op::Ref | Op::RefMut) => {
                let inner = tree.child(id, Role::Value);
                match inner {
                    Some(i) if self.starts(id, "&") => Pat::Ref(self.pat(i, found)),
                    Some(i) if self.kind(i) == Kind::Name => {
                        self.bind(tree.node(i).sym, true, None, found)
                    }
                    Some(i) if self.kind(i) == Kind::Item => {
                        // `ref x @ P`
                        return self.pat(i, found);
                    }
                    _ => Pat::Any,
                }
            }
            Kind::Tuple => {
                let kids: Vec<_> = tree.children(id).collect();
                let (before, after) = self.parts(&kids, found);
                Pat::Tuple(before, after)
            }
            Kind::List => {
                let mut parts = Vec::new();
                for k in tree.children(id) {
                    let rest = self.kind(k) == Kind::Spread
                        || self.kind(k) == Kind::Item
                            && tree
                                .child(k, Role::Value)
                                .is_some_and(|v| self.kind(v) == Kind::Spread);
                    let p = match (rest, tree.child(k, Role::Target)) {
                        (true, Some(t)) => self.pat(t, found),
                        (true, None) => self.add_pat(Pat::Any),
                        _ => self.pat(k, found),
                    };
                    parts.push((p, rest));
                }
                Pat::Slice(parts)
            }
            Kind::Item => {
                let sub = tree.child(id, Role::Value).map(|v| self.pat(v, found));
                match tree.child(id, Role::Target) {
                    Some(t) => {
                        let (by_ref, t) = match tree.child(t, Role::Value) {
                            Some(inner) if self.kind(t) == Kind::Unary => (true, inner),
                            _ => (false, t),
                        };
                        self.bind(tree.node(t).sym, by_ref, sub, found)
                    }
                    None => return sub.unwrap_or_else(|| self.add_pat(Pat::Any)),
                }
            }
            Kind::Set => {
                let kids: Vec<_> = tree.children(id).collect();
                Pat::Or(kids.into_iter().map(|k| self.pat(k, found)).collect())
            }
            Kind::Literal | Kind::Unary | Kind::Range | Kind::Call | Kind::Block | Kind::With => {
                Pat::Value(self.expr(id))
            }
            _ => Pat::Any,
        };
        self.add_pat(p)
    }
}

fn operator(op: Op) -> Option<BinOp> {
    Some(match op {
        Op::Add => BinOp::Add,
        Op::Sub => BinOp::Sub,
        Op::Mul => BinOp::Mul,
        Op::Div | Op::IntDiv => BinOp::Div,
        Op::Mod => BinOp::Rem,
        Op::BitAnd => BinOp::BitAnd,
        Op::BitOr => BinOp::BitOr,
        Op::BitXor | Op::Xor => BinOp::BitXor,
        Op::Shl => BinOp::Shl,
        Op::Shr | Op::UShr => BinOp::Shr,
        _ => return None,
    })
}

pub const NUMBERS: [(&str, Num); 16] = [
    ("i8", Num::I8),
    ("i16", Num::I16),
    ("i32", Num::I32),
    ("i64", Num::I64),
    ("i128", Num::I128),
    ("isize", Num::Isize),
    ("u8", Num::U8),
    ("u16", Num::U16),
    ("u32", Num::U32),
    ("u64", Num::U64),
    ("u128", Num::U128),
    ("usize", Num::Usize),
    ("f16", Num::F16),
    ("f32", Num::F32),
    ("f64", Num::F64),
    ("f128", Num::F128),
];

fn literal(op: Op, text: &str) -> Option<Lit> {
    let suffix = || {
        let hex = text.starts_with("0x");
        NUMBERS
            .iter()
            .find(|(s, _)| {
                text.len() > s.len() && text.ends_with(s) && !(hex && s.starts_with('f'))
            })
            .map(|(_, n)| *n)
    };
    Some(match op {
        Op::Str if text.starts_with('c') => Lit::CStr,
        Op::Str => Lit::Str,
        Op::Bytes if text.starts_with("b'") => Lit::Byte,
        Op::Bytes => Lit::ByteStr,
        Op::Char if text.starts_with('b') => Lit::Byte,
        Op::Char => Lit::Char,
        Op::Bool => Lit::Bool,
        Op::Int => match suffix() {
            Some(n @ (Num::F16 | Num::F32 | Num::F64 | Num::F128)) => Lit::Float(Some(n)),
            n => Lit::Int(n),
        },
        Op::Float => Lit::Float(suffix()),
        _ => return None,
    })
}
