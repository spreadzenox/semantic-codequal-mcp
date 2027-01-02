//! Names a change lost: still used bare, declared or imported at the base, and
//! now bound by nothing that covers the use, still imported by name from a
//! file that no longer offers them, still written as a member of a type that
//! no longer gives it, a C macro still used where it was included, or, in
//! lines a change wrote, imported from a project file that does not give the
//! name or bound nowhere in Python. When in doubt, say nothing.
use crate::{read, text};
use sci_engine::files;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Places told at once; the others are counted.
pub const SHOWN: usize = 20;

/// One place where a lost name is still used.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Lost {
    pub path: String,
    pub line: u32,
    pub name: String,
    /// Where it was, and where it is now when exactly one file declares it.
    pub was: String,
    /// Where it was declared at the base, when sci knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_line: Option<u32>,
}

/// `was declared here`; a name that never was is said as it is.
pub fn past(was: &str) -> String {
    if was.starts_with("imported from ") || was == "declared nowhere" { was.to_owned() } else { format!("was {was}") }
}

/// The place a `was` already names, for the fields beside it in the JSON.
fn declared(was: &str) -> (Option<String>, Option<u32>) {
    let place = was.split(';').next().unwrap_or("").trim();
    let Some(rest) = place.strip_prefix("declared in ").or_else(|| place.strip_prefix("offered again in ")).or_else(|| place.strip_prefix("in ")) else {
        return (None, None);
    };
    match rest.rsplit_once(':') {
        Some((file, line)) if !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()) => (Some(file.to_owned()), line.parse().ok()),
        _ => (Some(rest.to_owned()), None),
    }
}

/// The heading of the told places, for their number in all.
pub fn title(count: usize) -> String {
    if count == 1 {
        "1 name is used and nothing declares it any more:".into()
    } else {
        format!("{count} names are used and nothing declares them any more:")
    }
}

/// One lost name, with where it was declared and where it is still used.
struct Group<'a> {
    first: &'a Lost,
    uses: Vec<&'a Lost>,
}

/// The places by name and by where the name was declared: a name each of two
/// files declared its own is two names. The order is that of the first use.
fn groups(list: &[Lost]) -> Vec<Group<'_>> {
    let mut out: Vec<Group> = Vec::new();
    let mut at: HashMap<(String, Option<String>, Option<u32>), usize> = HashMap::new();
    for lost in list {
        let key = (lost.name.clone(), lost.declared_file.clone(), lost.declared_line);
        match at.get(&key) {
            Some(&n) => out[n].uses.push(lost),
            None => {
                at.insert(key, out.len());
                out.push(Group { first: lost, uses: vec![lost] });
            }
        }
    }
    out
}

/// Where the name was declared until now, and where it is now when sci knows.
fn until_now(lost: &Lost) -> String {
    let base = match (&lost.declared_file, lost.declared_line) {
        (Some(file), Some(line)) => format!("declared until now at {file}:{line}"),
        (Some(file), None) => format!("declared until now in {file}"),
        _ => past(lost.was.split(';').next().unwrap_or("")),
    };
    match lost.was.split(';').nth(1).map(str::trim) {
        Some(rest) => format!("{base}; {rest}"),
        None => base,
    }
}

/// One name as one line: where it was, then where it is still used.
fn said(group: &Group) -> String {
    let places: Vec<String> = group.uses.iter().take(5).map(|u| format!("{}:{}", u.path, u.line)).collect();
    let more = if group.uses.len() > 5 { format!(" and {} more", group.uses.len() - 5) } else { String::new() };
    format!("{}  {}  still used at {}{}", group.first.name, until_now(group.first), places.join(", "), more)
}

/// The told names, the heading first and how many more after.
pub fn block(list: &[Lost]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let groups = groups(list);
    let mut out = title(groups.len());
    for group in groups.iter().take(SHOWN) {
        out += &format!("\n{}", said(group));
    }
    if groups.len() > SHOWN {
        out += &format!("\nand {} more", groups.len() - SHOWN);
    }
    out
}

#[derive(Clone, Debug)]
struct ImportRec {
    module: String,
    original: String,
    local: String,
    line: u32,
    top: bool,
    star: bool,
    bare_star: bool,
    again: bool,
    statik: bool,
}

/// One binding: its name, the node whose subtree it covers, its place and,
/// in Python, whether a `global` put it at the top.
#[derive(Clone, Debug)]
struct Bind {
    name: String,
    scope: NodeId,
    pos: u32,
    global: bool,
}

struct Side {
    path: String,
    source: String,
    lang: Lang,
    facts: read::Facts,
    tree: Tree,
    parents: Vec<NodeId>,
    starts: Vec<u32>,
    top: BTreeMap<String, u32>,
    imports: Vec<ImportRec>,
    bound: HashSet<String>,
    binds: Vec<Bind>,
    bare: HashSet<String>,
    globals: HashSet<String>,
    package: String,
    namespace: String,
    broken: bool,
    eval: bool,
    include: bool,
}

impl Side {
    fn line(&self, at: u32) -> u32 {
        self.starts.partition_point(|s| *s <= at) as u32
    }

    fn imported(&self) -> BTreeMap<String, u32> {
        let mut out: BTreeMap<String, u32> = BTreeMap::new();
        for rec in &self.imports {
            if !rec.local.is_empty() && rec.local != "*" {
                out.entry(rec.local.clone()).or_insert(rec.line);
            }
        }
        out
    }
}

/// `$x` of PHP is `x` everywhere else here.
fn bare(lang: Lang, word: &str) -> &str {
    if lang == Lang::Php { word.trim_start_matches('$') } else { word }
}

/// Names that a target or a pattern binds.
pub(crate) fn targets(tree: &Tree, id: NodeId, out: &mut Vec<NodeId>) {
    let node = tree.node(id);
    match node.kind {
        Kind::Name => out.push(id),
        Kind::Map | Kind::List | Kind::Tuple | Kind::Spread | Kind::Entry | Kind::Composite | Kind::Binary | Kind::Unary | Kind::Set | Kind::Item => {
            for child in tree.children(id) {
                if !matches!(tree.node(child).role, Role::Key | Role::Type) {
                    targets(tree, child, out);
                }
            }
        }
        Kind::Assign => {
            if let Some(target) = tree.child(id, Role::Target) {
                targets(tree, target, out);
            }
        }
        _ => {}
    }
}

fn inserted(out: &mut BTreeMap<String, u32>, name: &str, line: u32) {
    if !name.is_empty() && name != "_" {
        out.entry(name.to_owned()).or_insert(line);
    }
}

/// Names declared at the top, through what only groups statements.
fn top_names(tree: &Tree, starts: &[u32], lang: Lang, id: NodeId, out: &mut BTreeMap<String, u32>) {
    let line = |at: u32| starts.partition_point(|s| *s <= at) as u32;
    for child in tree.children(id).collect::<Vec<_>>() {
        let node = tree.node(child);
        match node.kind {
            Kind::Function => inserted(out, bare(lang, tree.name(child)), line(node.start)),
            Kind::Class if node.op == Op::Namespace => top_names(tree, starts, lang, child, out),
            Kind::Class if node.op != Op::Impl => inserted(out, bare(lang, tree.name(child)), line(node.start)),
            Kind::Let | Kind::Assign => {
                let mut names = Vec::new();
                for target in tree.with_role(child, Role::Target) {
                    targets(tree, target, &mut names);
                }
                for name in names {
                    inserted(out, bare(lang, tree.name(name)), line(tree.node(name).start));
                }
            }
            Kind::If | Kind::Try | Kind::Block | Kind::Catch | Kind::With => top_names(tree, starts, lang, child, out),
            _ => {}
        }
    }
}

/// Whether a function stands in a class: its name binds nothing bare.
fn is_member(tree: &Tree, parents: &[NodeId], mut id: NodeId) -> bool {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        match tree.node(parent).kind {
            Kind::Class => return true,
            Kind::Function | Kind::Module => return false,
            _ => id = parent,
        }
    }
    false
}

/// Every name bound anywhere in the file: a doubt counts as a binding.
fn bound_names(tree: &Tree, parents: &[NodeId], lang: Lang) -> HashSet<String> {
    let wide = matches!(lang, Lang::Python | Lang::Ruby | Lang::Php);
    let mut out: HashSet<String> = HashSet::new();
    let mut add = |word: &str| {
        let word = bare(lang, word).trim_start_matches(['*', '&']);
        if !word.is_empty() && word != "_" && word != "*" && word != "/" {
            out.insert(word.to_owned());
        }
    };
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        match node.kind {
            Kind::Param => {
                add(tree.name(id));
                for pattern in tree.with_role(id, Role::Pattern) {
                    let mut names = Vec::new();
                    targets(tree, pattern, &mut names);
                    for name in names {
                        add(tree.name(name));
                    }
                }
            }
            Kind::Type if node.role == Role::TypeParam => add(tree.name(id)),
            Kind::Let => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for name in names {
                        add(tree.name(name));
                    }
                }
            }
            Kind::Assign if wide => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for name in names {
                        add(tree.name(name));
                    }
                }
            }
            Kind::Loop | Kind::Catch | Kind::Item | Kind::Clause => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for name in names {
                        add(tree.name(name));
                    }
                }
            }
            Kind::Case => {
                for pattern in tree.with_role(id, Role::Pattern) {
                    let mut names = Vec::new();
                    targets(tree, pattern, &mut names);
                    for name in names {
                        let word = tree.name(name);
                        // A capital in a pattern may be a constant that is used.
                        // In Python every bare name in a pattern captures.
                        if word.starts_with(|c: char| c.is_lowercase() || c == '_') || lang == Lang::Python {
                            add(word);
                        }
                    }
                }
            }
            Kind::Function if !node.is(flag::LAMBDA) && !tree.name(id).is_empty() && !is_member(tree, parents, id) => add(tree.name(id)),
            _ => {}
        }
    }
    out
}

/// Languages whose bindings are read by the scope that covers a use. Elsewhere
/// (an import in a Rust function, a lifetime) a name bound anywhere is a doubt.
fn scoped_lang(lang: Lang) -> bool {
    matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript)
}

/// The nearest ancestor of `id` with one of these kinds.
fn ancestor(tree: &Tree, parents: &[NodeId], mut id: NodeId, kinds: &[Kind]) -> Option<NodeId> {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return None;
        }
        if kinds.contains(&tree.node(parent).kind) {
            return Some(parent);
        }
        id = parent;
    }
    None
}

fn enclosing(tree: &Tree, parents: &[NodeId], id: NodeId, kinds: &[Kind]) -> NodeId {
    ancestor(tree, parents, id, kinds).unwrap_or(0)
}

/// `global` names and `nonlocal` names of each function, by the function.
fn scope_decls(tree: &Tree, parents: &[NodeId], source: &str) -> HashMap<NodeId, (HashSet<String>, HashSet<String>)> {
    let mut out: HashMap<NodeId, (HashSet<String>, HashSet<String>)> = HashMap::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::ScopeDecl {
            continue;
        }
        let Some(owner) = ancestor(tree, parents, id, &[Kind::Function]) else { continue };
        let rest = source.get(tree.node(id).start as usize..).unwrap_or("");
        let slot = if rest.starts_with("nonlocal") { &mut out.entry(owner).or_default().1 } else { &mut out.entry(owner).or_default().0 };
        for inner in tree.subtree(id).skip(1) {
            if tree.node(inner).kind == Kind::Name {
                slot.insert(tree.name(inner).to_owned());
            }
        }
    }
    out
}

/// The scope a Python binding at `id` gives `name`: the top when a `global`
/// says so, the function over a `nonlocal`, else function, class or top.
fn python_scope(tree: &Tree, parents: &[NodeId], decls: &HashMap<NodeId, (HashSet<String>, HashSet<String>)>, id: NodeId, name: &str) -> (NodeId, bool) {
    if let Some(owner) = ancestor(tree, parents, id, &[Kind::Function]) {
        if let Some((globals, nonlocals)) = decls.get(&owner) {
            if globals.contains(name) {
                return (0, true);
            }
            if nonlocals.contains(name) {
                return (ancestor(tree, parents, owner, &[Kind::Function]).unwrap_or(0), false);
            }
        }
    }
    (enclosing(tree, parents, id, &[Kind::Function, Kind::Class]), false)
}

/// Every binding of the file with the scope it covers.
fn binds_of(tree: &Tree, parents: &[NodeId], source: &str, lang: Lang, top: &BTreeMap<String, u32>, starts: &[u32]) -> Vec<Bind> {
    let decls = scope_decls(tree, parents, source);
    let mut out: Vec<Bind> = Vec::new();
    let push = |out: &mut Vec<Bind>, word: &str, scope: NodeId, pos: u32, global: bool| {
        let word = bare(lang, word).trim_start_matches(['*', '&']);
        if !word.is_empty() && word != "_" && word != "*" && word != "/" {
            out.push(Bind { name: word.to_owned(), scope, pos, global });
        }
    };
    let bind_scope = |id: NodeId, word: &str| -> (NodeId, bool) {
        if lang == Lang::Python {
            python_scope(tree, parents, &decls, id, word)
        } else {
            (enclosing(tree, parents, id, &[Kind::Function]), false)
        }
    };
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        match node.kind {
            Kind::Param => {
                let scope = enclosing(tree, parents, id, &[Kind::Function]);
                push(&mut out, tree.name(id), scope, node.start, false);
                for pattern in tree.with_role(id, Role::Pattern) {
                    let mut names = Vec::new();
                    targets(tree, pattern, &mut names);
                    for at in names {
                        push(&mut out, tree.name(at), scope, tree.node(at).start, false);
                    }
                }
            }
            Kind::Type if node.role == Role::TypeParam => {
                let scope = parents.get(id as usize).copied().filter(|p| *p != u32::MAX).unwrap_or(0);
                push(&mut out, tree.name(id), scope, node.start, false);
            }
            Kind::Let => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        let (scope, global) = if lang == Lang::Python {
                            python_scope(tree, parents, &decls, id, word)
                        } else if matches!(lang, Lang::JavaScript | Lang::TypeScript) && !node.is(flag::STATIC) {
                            (enclosing(tree, parents, id, &[Kind::Block]), false)
                        } else {
                            (enclosing(tree, parents, id, &[Kind::Function]), false)
                        };
                        push(&mut out, word, scope, tree.node(at).start, global);
                    }
                }
            }
            Kind::Assign if lang == Lang::Python => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        let (scope, global) = python_scope(tree, parents, &decls, id, word);
                        push(&mut out, word, scope, tree.node(at).start, global);
                    }
                }
            }
            Kind::Loop => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        let (scope, global) = if lang == Lang::Python { python_scope(tree, parents, &decls, id, word) } else { (id, false) };
                        push(&mut out, word, scope, tree.node(at).start, global);
                    }
                }
            }
            Kind::Catch => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        let (scope, global) = if lang == Lang::Python { python_scope(tree, parents, &decls, id, word) } else { (id, false) };
                        push(&mut out, word, scope, tree.node(at).start, global);
                    }
                }
            }
            Kind::Item => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        let (scope, global) = bind_scope(id, word);
                        push(&mut out, word, scope, tree.node(at).start, global);
                    }
                }
            }
            Kind::Clause => {
                for target in tree.with_role(id, Role::Target) {
                    let mut names = Vec::new();
                    targets(tree, target, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        let (scope, global) = if lang == Lang::Python {
                            (ancestor(tree, parents, id, &[Kind::Comp]).unwrap_or_else(|| enclosing(tree, parents, id, &[Kind::Function, Kind::Class])), false)
                        } else {
                            (enclosing(tree, parents, id, &[Kind::Function]), false)
                        };
                        push(&mut out, word, scope, tree.node(at).start, global);
                    }
                }
            }
            Kind::Case => {
                for pattern in tree.with_role(id, Role::Pattern) {
                    let mut names = Vec::new();
                    targets(tree, pattern, &mut names);
                    for at in names {
                        let word = tree.name(at);
                        if word.starts_with(|c: char| c.is_lowercase() || c == '_') || lang == Lang::Python {
                            let (scope, global) = bind_scope(id, word);
                            push(&mut out, word, scope, tree.node(at).start, global);
                        }
                    }
                }
            }
            Kind::Function if !node.is(flag::LAMBDA) && !tree.name(id).is_empty() => {
                if lang != Lang::Python && is_member(tree, parents, id) {
                    continue;
                }
                let word = tree.name(id).to_owned();
                let (scope, global) = bind_scope(id, &word);
                push(&mut out, &word, scope, node.start, global);
            }
            Kind::Class if node.op != Op::Impl && !tree.name(id).is_empty() => {
                let word = tree.name(id).to_owned();
                let (scope, global) = bind_scope(id, &word);
                push(&mut out, &word, scope, node.start, global);
            }
            Kind::Import => {
                let mut named_any = false;
                for child in tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName) {
                    named_any = true;
                    if let Some(target) = tree.child(child, Role::Target) {
                        let word = tree.name(target).to_owned();
                        let (scope, global) = bind_scope(child, &word);
                        push(&mut out, &word, scope, tree.node(child).start, global);
                    } else {
                        let word = tree.name(child).to_owned();
                        if word != "*" {
                            let (scope, global) = bind_scope(child, &word);
                            push(&mut out, &word, scope, tree.node(child).start, global);
                        }
                    }
                }
                if !named_any && lang == Lang::Python {
                    let module = tree.name(id).to_owned();
                    if let Some(word) = module.split('.').find(|w| !w.is_empty()) {
                        let word = word.to_owned();
                        let (scope, global) = python_scope(tree, parents, &decls, id, &word);
                        push(&mut out, &word, scope, node.start, global);
                    }
                }
            }
            _ => {}
        }
    }
    for (name, line) in top {
        let pos = starts.get(line.saturating_sub(1) as usize).copied().unwrap_or(0);
        out.push(Bind { name: name.clone(), scope: 0, pos, global: false });
    }
    out
}

/// Whether a binding covers the use at `use_id`.
fn bound_at(side: &Side, name: &str, use_id: NodeId) -> bool {
    if !scoped_lang(side.lang) {
        return side.top.contains_key(name) || side.bound.contains(name) || side.imports.iter().any(|r| r.local == name);
    }
    let tree = &side.tree;
    for bind in &side.binds {
        if bind.name != name {
            continue;
        }
        if !(bind.scope <= use_id && use_id < bind.scope + tree.node(bind.scope).size) {
            continue;
        }
        if side.lang == Lang::Python && tree.node(bind.scope).kind == Kind::Class {
            let mut cur = use_id;
            let mut blocked = false;
            while let Some(&parent) = side.parents.get(cur as usize) {
                if parent == u32::MAX || parent == bind.scope {
                    break;
                }
                if matches!(tree.node(parent).kind, Kind::Function | Kind::Class) {
                    blocked = true;
                    break;
                }
                cur = parent;
            }
            if blocked {
                continue;
            }
        }
        return true;
    }
    false
}

/// Whether a use that runs when the file loads has every binding below it,
/// though the base had one above a use there.
fn python_late(old: &Side, now: &Side, name: &str, use_id: NodeId) -> bool {
    let tree = &now.tree;
    let mut cur = use_id;
    let mut enclosing_class: Option<NodeId> = None;
    while let Some(&parent) = now.parents.get(cur as usize) {
        if parent == u32::MAX {
            break;
        }
        if tree.node(parent).kind == Kind::Class && enclosing_class.is_none() {
            enclosing_class = Some(parent);
        }
        if tree.node(parent).kind == Kind::Function && tree.node(cur).role == Role::Body {
            return false;
        }
        cur = parent;
    }
    let use_pos = tree.node(use_id).start;
    let mut any = false;
    for bind in &now.binds {
        if bind.name != name {
            continue;
        }
        if bind.global {
            return false;
        }
        if bind.scope != 0 && Some(bind.scope) != enclosing_class {
            continue;
        }
        any = true;
        if bind.pos <= use_pos {
            return false;
        }
    }
    if !any {
        return false;
    }
    let seen = occurrences(old);
    let Some(base_uses) = seen.get(name) else { return false };
    let class_name = enclosing_class.map(|c| tree.name(c).to_owned());
    for bind in &old.binds {
        if bind.name != name || bind.global {
            continue;
        }
        let relevant = bind.scope == 0 || (class_name.is_some() && old.tree.node(bind.scope).kind == Kind::Class && Some(old.tree.name(bind.scope).to_owned()) == class_name);
        if !relevant {
            continue;
        }
        let line = old.line(bind.pos);
        if base_uses.iter().any(|l| line < *l) {
            return true;
        }
    }
    false
}

fn package_of(source: &str) -> String {
    for line in source.lines() {
        let Some(rest) = line.trim_start().strip_prefix("package") else { continue };
        if rest.starts_with(text::is_word) {
            continue;
        }
        let name: String = rest.trim_start().chars().take_while(|c| text::is_word(*c) || *c == '.').collect();
        if !name.is_empty() {
            return name.trim_end_matches('.').to_owned();
        }
    }
    String::new()
}

/// The first `namespace` a text declares, dotted: `App\Lib` is `App.Lib`.
fn namespace_of(source: &str) -> String {
    for line in source.lines() {
        let Some(rest) = line.trim_start().strip_prefix("namespace") else { continue };
        if rest.starts_with(text::is_word) {
            continue;
        }
        let name: String = rest.trim_start().chars().take_while(|c| text::is_word(*c) || *c == '\\' || *c == '.').collect();
        if !name.is_empty() {
            return name.trim_end_matches(['\\', '.']).replace('\\', ".");
        }
    }
    String::new()
}

/// Whether `id` stands inside a function, or a class that is no namespace.
fn inside_function(tree: &Tree, parents: &[NodeId], mut id: NodeId) -> bool {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = tree.node(parent);
        if node.kind == Kind::Function || node.kind == Kind::Class && node.op != Op::Namespace {
            return true;
        }
        id = parent;
    }
    false
}

/// Whether `id` stands in a module written inside its file.
fn in_module(tree: &Tree, parents: &[NodeId], mut id: NodeId) -> bool {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = tree.node(parent);
        if node.kind == Kind::Class && node.op == Op::Namespace {
            return true;
        }
        id = parent;
    }
    false
}

fn side(path: &str, source: &str) -> Option<Side> {
    let tree = sci_langs::read(path, source)?;
    let facts = read::read_tree(path, source, text::is_test(path), &tree)?;
    let lang = tree.lang;
    let mut starts = vec![0];
    starts.extend(source.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1));
    let line = |at: u32| starts.partition_point(|s| *s <= at) as u32;
    let parents = tree.parents();
    let mut top: BTreeMap<String, u32> = BTreeMap::new();
    for decl in &facts.decls {
        if decl.parent == read::NONE {
            inserted(&mut top, bare(lang, &decl.name), decl.line);
        }
    }
    top_names(&tree, &starts, lang, 0, &mut top);
    let mut imports = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::Import {
            continue;
        }
        let node = tree.node(id);
        let module = tree.name(id).to_owned();
        let rest = source.get(node.start as usize..).unwrap_or("");
        let again = lang == Lang::Rust && rest.starts_with("pub") || matches!(lang, Lang::JavaScript | Lang::TypeScript) && rest.starts_with("export");
        let top_import = !inside_function(&tree, &parents, id);
        for child in tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName) {
            let original = tree.name(child).to_owned();
            let target = tree.child(child, Role::Target);
            let local = target.map_or_else(|| original.clone(), |t| bare(lang, tree.name(t)).to_owned());
            imports.push(ImportRec {
                module: module.clone(),
                original,
                star: false,
                bare_star: false,
                local,
                line: line(tree.node(child).start),
                top: top_import,
                again,
                statik: tree.node(id).is(flag::STATIC),
            });
            let rec = imports.last_mut().expect("pushed above");
            rec.star = rec.original == "*";
            // `mod tests { use super::*; }` opens this very file: nothing it lost comes back.
            if rec.star && lang == Lang::Rust && rec.module == "super" && in_module(&tree, &parents, id) {
                continue;
            }
            rec.bare_star = rec.star && target.is_none();
        }
    }
    let mut globals: HashSet<String> = HashSet::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::Member {
            continue;
        }
        if let Some(object) = tree.child(id, Role::Object) {
            if matches!(tree.name(object), "window" | "globalThis" | "global") {
                globals.insert(tree.name(id).to_owned());
            }
        }
    }
    if source.contains("declare global") {
        globals.extend(top.keys().cloned());
    }
    let bare_words: HashSet<String> = facts.uses.iter().filter(|u| u.how == read::How::Bare).map(|u| u.word.clone()).collect();
    let eval = text::words(source).any(|(_, w)| w.trim_end_matches(['!', '?']) == "eval");
    let include = source.contains("include!");
    let broken = facts.broken || !tree.limit.is_empty();
    let bound = bound_names(&tree, &parents, lang);
    let binds = binds_of(&tree, &parents, source, lang, &top, &starts);
    Some(Side {
        path: path.to_owned(),
        source: source.to_owned(),
        lang,
        facts,
        tree,
        parents,
        starts,
        top,
        imports,
        bound,
        binds,
        bare: bare_words,
        globals,
        package: package_of(source),
        namespace: namespace_of(source),
        broken,
        eval,
        include,
    })
}

/// What a file offers to who imports it by name.
fn offered(side: &Side) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for decl in &side.facts.decls {
        if decl.parent != read::NONE {
            continue;
        }
        let name = bare(side.lang, &decl.name).to_owned();
        match side.lang {
            Lang::TypeScript | Lang::JavaScript => {
                if decl.public {
                    out.insert(name.clone());
                }
                if decl.default {
                    out.insert(name);
                    out.insert("default".into());
                }
            }
            Lang::Rust | Lang::Go => {
                if decl.public {
                    out.insert(name);
                }
            }
            _ => {
                out.insert(name);
            }
        }
    }
    for name in side.facts.again.keys() {
        out.insert(name.clone());
    }
    for (alias, original) in &side.facts.renamed {
        if side.facts.again.contains_key(original) {
            out.insert(alias.clone());
        }
    }
    if side.lang == Lang::Python {
        for rec in &side.imports {
            if rec.top && !rec.local.is_empty() && rec.local != "*" {
                out.insert(rec.local.clone());
            }
        }
    }
    if let Some(whole) = &side.facts.whole {
        out.insert(bare(side.lang, whole).to_owned());
        out.insert("default".into());
    }
    out
}

/// Whether a declaration at the top can be named from another file: in a
/// language with exports, only what it exports. A script that exports
/// nothing offers none of its names.
fn seen_outside(side: &Side, decl: &read::Decl) -> bool {
    let name = bare(side.lang, &decl.name);
    match side.lang {
        Lang::JavaScript | Lang::TypeScript => {
            decl.default
                || side.facts.again.contains_key(name)
                || side.facts.whole.as_deref() == Some(name)
                || decl.public && side.facts.modular
        }
        Lang::Rust | Lang::Go | Lang::C | Lang::Cpp => decl.public,
        _ => true,
    }
}

/// Whether what stands now still offers `name`, by declaring it, offering it
/// again, opening a star or, in Python, answering `__getattr__`.
fn still_offers(side: Option<&Side>, name: &str, offered_now: &HashSet<String>) -> bool {
    let Some(side) = side else { return false };
    side.top.contains_key(name)
        || offered_now.contains(name)
        || !side.facts.stars.is_empty()
        || side.imports.iter().any(|r| r.bare_star)
        || side.lang == Lang::Python && side.top.contains_key("__getattr__")
}

/// Whether Python code here may make names at run time: code run in the file's
/// own names, or the table of its names handed on or written to. A word of a
/// comment, a read of the table and code run in names of its own make none.
fn python_dynamic(source: &str) -> bool {
    text::words(source).any(|(at, word)| {
        let before = source[..at].trim_end_matches([' ', '\t']);
        let after = &source[at + word.len()..];
        if before.ends_with(['.', '"', '\'']) || !after.starts_with('(') {
            return false;
        }
        match word {
            "exec" => !own_names(&after[1..]),
            "globals" | "vars" => {
                let Some(rest) = after.strip_prefix("()") else { return false };
                let read = [".get(", ".items(", ".keys(", ".values(", ".copy("].iter().any(|r| rest.starts_with(r));
                let asked = before.ends_with("in") && !before[..before.len() - 2].ends_with(text::is_word);
                !read && !asked
            }
            _ => false,
        }
    })
}

/// Whether the arguments of an `exec`, from after its bracket, give the code names of its own.
fn own_names(args: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (at, c) in args.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), '\n') => return false,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') if depth == 0 => return false,
            (None, ')' | ']' | '}') => depth -= 1,
            (None, ',') if depth == 0 => {
                let given = args[at + 1..].trim_start();
                return given.starts_with(text::is_word) && !["globals", "vars", "locals"].iter().any(|w| given.starts_with(w)) || given.starts_with('{');
            }
            _ => {}
        }
    }
    false
}

fn unquote(text: &str) -> Option<String> {
    let start = text.find(['"', '\''])?;
    let quote = text[start..].chars().next()?;
    let inner = &text[start + quote.len_utf8()..];
    let end = inner.rfind(quote)?;
    if !inner[end + quote.len_utf8()..].is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut chars = inner[..end].chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => return None,
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

enum PyAll {
    None,
    List(HashSet<String>),
    Unknown,
}

/// `__all__` of a Python file, when it is a plain list of texts.
fn py_all_of(side: &Side) -> PyAll {
    let tree = &side.tree;
    let mut found = PyAll::None;
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if !matches!(node.kind, Kind::Let | Kind::Assign) {
            continue;
        }
        if ancestor(tree, &side.parents, id, &[Kind::Function, Kind::Class]).is_some() {
            continue;
        }
        let mut names = Vec::new();
        for target in tree.with_role(id, Role::Target) {
            targets(tree, target, &mut names);
        }
        if !names.iter().any(|at| tree.name(*at) == "__all__") {
            continue;
        }
        if node.op != Op::None {
            return PyAll::Unknown;
        }
        let Some(value) = tree.child(id, Role::Value) else { return PyAll::Unknown };
        if !matches!(tree.node(value).kind, Kind::List | Kind::Tuple | Kind::Set) {
            return PyAll::Unknown;
        }
        let mut set: HashSet<String> = HashSet::new();
        let mut literal = true;
        for child in tree.children(value) {
            let kid = tree.node(child);
            if kid.kind == Kind::Literal && kid.op == Op::Str {
                match unquote(tree.name(child)) {
                    Some(word) => {
                        set.insert(word);
                    }
                    None => {
                        literal = false;
                        break;
                    }
                }
            } else {
                literal = false;
                break;
            }
        }
        found = if literal { PyAll::List(set) } else { PyAll::Unknown };
    }
    found
}

/// What a Python module is known to give, by its reading.
#[derive(Clone)]
enum PyMod {
    Missing,
    Unknown,
    Go { names: HashSet<String>, stars: Vec<String>, getattr: bool },
}

fn py_mod(root: &Path, base: &str, path: &str, at_base: bool, cache: &mut HashMap<(String, bool), PyMod>) -> PyMod {
    let key = (path.to_owned(), at_base);
    if let Some(found) = cache.get(&key) {
        return found.clone();
    }
    let text = if at_base {
        files::at(root, base, path).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
    } else {
        files::text(&root.join(path)).ok()
    };
    let Some(text) = text else {
        cache.insert(key, PyMod::Missing);
        return PyMod::Missing;
    };
    let parsed = match side(path, &text) {
        Some(s) if !s.broken && s.lang == Lang::Python && !python_dynamic(&s.source) => {
            let getattr = s.top.contains_key("__getattr__") || s.binds.iter().any(|b| b.scope == 0 && b.name == "__getattr__");
            match py_all_of(&s) {
                PyAll::List(names) => PyMod::Go { names, stars: Vec::new(), getattr },
                PyAll::Unknown => PyMod::Unknown,
                PyAll::None => {
                    let mut names: HashSet<String> = s.top.keys().filter(|n| !n.starts_with('_')).cloned().collect();
                    names.extend(s.binds.iter().filter(|b| b.scope == 0 && !b.name.starts_with('_')).map(|b| b.name.clone()));
                    let stars: Vec<String> = s.imports.iter().filter(|r| r.bare_star).map(|r| r.module.clone()).collect();
                    PyMod::Go { names, stars, getattr }
                }
            }
        }
        _ => PyMod::Unknown,
    };
    cache.insert(key, parsed.clone());
    parsed
}

/// The names a Python module gives to a star import, stars of it followed.
/// `None` when one of them is not known.
fn star_gives(root: &Path, base: &str, path: &str, at_base: bool, names: &HashSet<String>, cache: &mut HashMap<(String, bool), PyMod>, seen: &mut HashSet<String>) -> Option<HashSet<String>> {
    if !seen.insert(path.to_owned()) {
        return Some(HashSet::new());
    }
    let (mut out, stars) = match py_mod(root, base, path, at_base, cache) {
        PyMod::Missing => return Some(HashSet::new()),
        PyMod::Unknown => return None,
        PyMod::Go { names, stars, .. } => (names, stars),
    };
    for module in &stars {
        let resolved = python_file(path, module, names)?;
        out.extend(star_gives(root, base, &resolved, at_base, names, cache, seen)?);
    }
    Some(out)
}

/// What a script module is known to give, by its reading.
#[derive(Clone)]
enum TsMod {
    Missing,
    Unknown,
    Go { names: HashSet<String>, stars: Vec<String> },
}

fn ts_mod(root: &Path, base: &str, path: &str, at_base: bool, cache: &mut HashMap<(String, bool), TsMod>) -> TsMod {
    let key = (path.to_owned(), at_base);
    if let Some(found) = cache.get(&key) {
        return found.clone();
    }
    let text = if at_base {
        files::at(root, base, path).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
    } else {
        files::text(&root.join(path)).ok()
    };
    let Some(text) = text else {
        cache.insert(key, TsMod::Missing);
        return TsMod::Missing;
    };
    let parsed = match side(path, &text) {
        Some(s) if !s.broken && s.lang.family() == Lang::TypeScript && s.facts.whole.is_none() => {
            let stars: Vec<String> = s.imports.iter().filter(|r| r.again && r.star).map(|r| r.module.clone()).collect();
            // `@Component({…}) export class Page`: a line that exports says what it exports.
            let mut names = offered(&s);
            names.extend(s.source.lines().filter_map(|l| l.split_once("export ")).flat_map(|(_, rest)| text::words(rest)).map(|(_, w)| w.to_owned()));
            TsMod::Go { names, stars }
        }
        _ => TsMod::Unknown,
    };
    cache.insert(key, parsed.clone());
    parsed
}

/// The names a script module gives, its re-exported stars followed.
fn ts_gives(root: &Path, base: &str, path: &str, at_base: bool, names: &HashSet<String>, cache: &mut HashMap<(String, bool), TsMod>, seen: &mut HashSet<String>) -> Option<HashSet<String>> {
    if !seen.insert(path.to_owned()) {
        return Some(HashSet::new());
    }
    let (mut out, stars) = match ts_mod(root, base, path, at_base, cache) {
        TsMod::Missing => return Some(HashSet::new()),
        TsMod::Unknown => return None,
        TsMod::Go { names, stars } => (names, stars),
    };
    for module in &stars {
        let resolved = script_file(path, module, names)?;
        out.extend(ts_gives(root, base, &resolved, at_base, names, cache, seen)?);
    }
    Some(out)
}

/// Whether the file at `path` writes `word` anywhere, in code or not.
fn speaks_of(root: &Path, path: &str, word: &str, read: &mut HashMap<String, HashSet<String>>) -> bool {
    let words = read.entry(path.to_owned()).or_insert_with(|| files::text(&root.join(path)).map(|t| text::words(&t).map(|(_, w)| w.to_owned()).collect()).unwrap_or_default());
    words.contains(word)
}

/// Whether a declaration file stands beside a script and says its types.
fn typed_beside(path: &str, names: &HashSet<String>) -> bool {
    let Some((stem, end)) = path.rsplit_once('.') else { return false };
    let types = match end {
        "js" | "jsx" => "d.ts",
        "mjs" => "d.mts",
        "cjs" => "d.cts",
        _ => return false,
    };
    names.contains(&format!("{stem}.{types}")) || names.contains(&format!("{stem}.d.ts"))
}

/// Whether an absolute module path starts where this file may import from: the
/// top, a `src`, or a folder over the file. `types` is not `vendor/lib/types`.
pub(crate) fn rooted(importer: &str, module: &str, target: &str) -> bool {
    if module.starts_with('.') {
        return true;
    }
    let file = target.strip_suffix("/__init__.py").or_else(|| target.strip_suffix(".py")).unwrap_or(target);
    let Some(over) = file.strip_suffix(&module.replace('.', "/")) else { return false };
    over.is_empty() || over == "src/" || over.ends_with("/src/") || over.ends_with('/') && importer.starts_with(over)
}

/// Whether `name` is a submodule file of `module`, which a from-import reaches.
fn has_submodule(importer: &str, module: &str, name: &str, target: &str, names: &HashSet<String>) -> bool {
    let dots = module.bytes().take_while(|b| *b == b'.').count();
    let rest: Vec<&str> = module[dots..].split('.').filter(|s| !s.is_empty()).collect();
    let mut bases: Vec<String> = Vec::new();
    if !rest.is_empty() {
        bases.push(rest.join("/"));
    }
    if dots > 0 {
        let mut parts: Vec<&str> = folder(importer).split('/').filter(|s| !s.is_empty()).collect();
        let keep = parts.len().saturating_sub(dots - 1);
        parts.truncate(keep);
        parts.extend(rest.iter().copied());
        bases.push(parts.join("/"));
    }
    if let Some(dir) = target.strip_suffix("/__init__.py") {
        bases.push(dir.to_owned());
    } else if let Some(stem) = target.strip_suffix(".py") {
        bases.push(stem.to_owned());
    }
    for base in &bases {
        for cand in [if base.is_empty() { format!("{name}.py") } else { format!("{base}/{name}.py") }, if base.is_empty() { format!("{name}/__init__.py") } else { format!("{base}/{name}/__init__.py") }] {
            if names.contains(&cand) || names.iter().any(|p| p.ends_with(&format!("/{cand}"))) {
                return true;
            }
        }
    }
    false
}

/// `12,3`, or `12` for one line.
fn diff_part(text: &str) -> Option<(u32, u32)> {
    match text.split_once(',') {
        Some((first, count)) => Some((first.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// The path after `+++ `: git quotes one that has a quote, and ends with a tab one that has a space.
fn diff_named(text: &str) -> Option<String> {
    let text = text.trim_end_matches(['\t', '\r']);
    match text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(quoted) => Some(quoted.strip_prefix("b/")?.replace("\\\"", "\"").replace("\\\\", "\\")),
        None => Some(text.strip_prefix("b/")?.to_owned()),
    }
}

/// The lines a `git diff --unified=0` adds or changes, by file.
fn wrote_lines(diff: &str) -> HashMap<String, Vec<(u32, u32)>> {
    let mut out: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
    let (mut path, mut left) = (None, 0u32);
    for line in diff.split('\n') {
        if left > 0 {
            left -= u32::from(!line.starts_with('\\'));
        } else if let Some(name) = line.strip_prefix("+++ ") {
            path = diff_named(name);
        } else if let Some((old, new)) = line.strip_prefix("@@ -").and_then(|l| l.split_once(" @@")).and_then(|(l, _)| l.split_once(" +")) {
            let (Some((_, gone)), Some((first, count))) = (diff_part(old), diff_part(new)) else { continue };
            left = gone + count;
            if let (Some(path), true) = (&path, count > 0) {
                out.entry(path.clone()).or_default().push((first, first + count - 1));
            }
        }
    }
    out
}

/// The lines the change wrote in the `paths` files: every line of a file the
/// base did not hold, the added lines of the others read from git.
fn changed_lines(root: &Path, base: &str, paths: &[String], old_texts: &HashMap<String, Option<String>>) -> HashMap<String, Vec<(u32, u32)>> {
    let mut out: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
    for path in paths {
        if matches!(old_texts.get(path), Some(None)) {
            out.insert(path.clone(), vec![(1, u32::MAX)]);
        }
    }
    let mut args: Vec<&str> = vec!["-c", "core.quotePath=false", "diff", "--unified=0", "--relative", "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", "--src-prefix=a/", "--dst-prefix=b/", "--diff-filter=d", base, "--"];
    args.extend(paths.iter().map(|p| p.as_str()));
    if let Some(bytes) = files::git(root, &args) {
        for (path, ranges) in wrote_lines(&String::from_utf8_lossy(&bytes)) {
            out.entry(path).or_default().extend(ranges);
        }
    }
    out
}

fn in_changed(lines: &HashMap<String, Vec<(u32, u32)>>, path: &str, line: u32) -> bool {
    lines.get(path).is_some_and(|ranges| ranges.iter().any(|(from, to)| *from <= line && line <= *to))
}

/// Whether `id` stands in a `try` whose handler names `NameError`.
fn in_nameerror_try(side: &Side, mut id: NodeId) -> bool {
    let tree = &side.tree;
    while let Some(&parent) = side.parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        if tree.node(parent).kind == Kind::Try {
            for catch in tree.with_role(parent, Role::Catch) {
                for inner in tree.subtree(catch) {
                    if tree.node(inner).kind == Kind::Type && text::words(tree.name(inner)).any(|(_, w)| w == "NameError") {
                        return true;
                    }
                }
            }
        }
        id = parent;
    }
    false
}

/// Whether `id` stands in an `if TYPE_CHECKING` part.
fn in_type_checking(side: &Side, mut id: NodeId) -> bool {
    let tree = &side.tree;
    while let Some(&parent) = side.parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        if tree.node(parent).kind == Kind::If {
            if let Some(cond) = tree.child(parent, Role::Cond) {
                let slice = side.source.get(tree.node(cond).start as usize..tree.node(cond).end as usize).unwrap_or("");
                if text::words(slice).any(|(_, w)| w == "TYPE_CHECKING") {
                    return true;
                }
            }
        }
        id = parent;
    }
    false
}

/// Whether an ancestor of `id` has this kind or this role.
fn above(tree: &Tree, parents: &[NodeId], mut id: NodeId, kind: impl Fn(Kind) -> bool, role: impl Fn(Role) -> bool) -> bool {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = tree.node(parent);
        if kind(node.kind) || role(node.role) {
            return true;
        }
        id = parent;
    }
    false
}

/// Whether `id` stands in `defined(name)`, which asks without using.
fn in_defined(tree: &Tree, parents: &[NodeId], mut id: NodeId) -> bool {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = tree.node(parent);
        if node.kind == Kind::Unary && node.op == Op::Defined {
            return true;
        }
        id = parent;
    }
    false
}

/// Bare uses in a file, by name and line: a name in a string, a key, a member,
/// a named argument or a label is none, and a shorthand is one.
fn occurrences(side: &Side) -> BTreeMap<String, BTreeSet<u32>> {
    occurrences_at(side).into_iter().map(|(name, places)| (name, places.into_iter().map(|(line, _)| line).collect())).collect()
}

/// The same uses with the node of each: what covers it is read there.
fn occurrences_at(side: &Side) -> BTreeMap<String, Vec<(u32, NodeId)>> {
    let tree = &side.tree;
    let mut out: BTreeMap<String, Vec<(u32, NodeId)>> = BTreeMap::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        match node.kind {
            Kind::Name => {
                if matches!(node.role, Role::Target | Role::Pattern | Role::Key) {
                    continue;
                }
                if above(tree, &side.parents, id, |k| matches!(k, Kind::Import | Kind::ScopeDecl | Kind::Label), |r| matches!(r, Role::Target | Role::Pattern)) {
                    continue;
                }
                if in_defined(tree, &side.parents, id) {
                    continue;
                }
                let word = bare(side.lang, tree.name(id));
                if !word.is_empty() && word != "_" {
                    out.entry(word.to_owned()).or_default().push((side.line(node.start), id));
                }
            }
            Kind::Type if node.role != Role::TypeParam => {
                if above(tree, &side.parents, id, |k| k == Kind::Import, |_| false) {
                    continue;
                }
                let written = tree.name(id);
                for (at, word) in text::words(written) {
                    // `Pick<Panel, "render">`: a text is no name.
                    if written[..at].trim_end().ends_with(['.', ':', '"', '\'', '`']) {
                        continue;
                    }
                    let word = if side.lang == Lang::Ruby { word } else { word.trim_end_matches(['?', '!']) };
                    let word = bare(side.lang, word);
                    if !word.is_empty() && word != "_" {
                        out.entry(word.to_owned()).or_default().push((side.line(node.start), id));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The last word of a written name: `Ns.T` and `A::T<U>` give `T`.
fn last_seg(text: &str) -> String {
    let base = text.split('<').next().unwrap_or(text);
    text::words(base).last().map_or(String::new(), |(_, w)| w.trim_end_matches(['!', '?']).to_owned())
}

/// A member name as it is written elsewhere: `$x` of PHP is `x`, and `x!` is `x` outside Ruby.
fn member_word(lang: Lang, word: &str) -> String {
    let word = bare(lang, word);
    let word = if lang == Lang::Ruby { word } else { word.trim_end_matches(['!', '?']) };
    word.to_owned()
}

/// Whether `id` is a plain dotted name: a name, or a member of one.
fn plain_chain(tree: &Tree, id: NodeId) -> bool {
    match tree.node(id).kind {
        Kind::Name | Kind::Type => true,
        Kind::Member => tree.child(id, Role::Object).is_some_and(|o| plain_chain(tree, o)),
        _ => false,
    }
}

/// The type a member stands on, when it is written as a plain name: `Helper` in
/// `Ns.Helper.Twice` and in `Helper::twice`, nothing for a call or a value.
fn type_segment(tree: &Tree, object: NodeId) -> Option<String> {
    match tree.node(object).kind {
        Kind::Name => {
            let word = tree.name(object);
            (!word.is_empty() && !word.contains(['.', ':'])).then(|| word.to_owned())
        }
        Kind::Member => plain_chain(tree, object).then(|| last_seg(tree.name(object))),
        Kind::Type => {
            let seg = last_seg(tree.name(object));
            (!seg.is_empty()).then_some(seg)
        }
        _ => None,
    }
}

/// Members written in a class or an `impl`: their type, their name, their line.
fn tree_members(side: &Side) -> Vec<(String, String, u32)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String, u32)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let here = tree.node(id);
        let ruby_module = side.lang == Lang::Ruby && here.op == Op::Namespace;
        if here.kind != Kind::Class || (here.op == Op::Namespace && !ruby_module) {
            continue;
        }
        let mut ty = last_seg(tree.name(id));
        if ty.is_empty() {
            // `impl Trait for T` names no class; the type child does.
            if let Some(t) = tree.child(id, Role::Type) {
                ty = last_seg(tree.name(t));
            }
        }
        if ty.is_empty() {
            continue;
        }
        let mut parts: Vec<NodeId> = Vec::new();
        for child in tree.children(id) {
            let node = tree.node(child);
            if node.kind == Kind::Block && node.role == Role::Body {
                parts.extend(tree.children(child));
            } else {
                parts.push(child);
            }
        }
        for child in parts {
            match tree.node(child).kind {
                Kind::Function => {
                    // A module gives its singleton methods under its name, not its instance ones.
                    if ruby_module && !tree.node(child).is(flag::STATIC) {
                        continue;
                    }
                    let name = last_seg(&member_word(side.lang, tree.name(child)));
                    if !name.is_empty() {
                        let node = tree.node(child);
                        let text = side.source.get(node.start as usize..node.end as usize).unwrap_or("");
                        let at = text::words(text).find(|(_, w)| last_seg(&member_word(side.lang, w)) == name).map_or(node.start, |(off, _)| node.start + off as u32);
                        out.push((ty.clone(), name, side.line(at)));
                    }
                }
                Kind::Let | Kind::Assign => {
                    let mut names = Vec::new();
                    for target in tree.with_role(child, Role::Target) {
                        targets(tree, target, &mut names);
                    }
                    for at in names {
                        let line = side.line(tree.node(at).start);
                        let name = member_word(side.lang, tree.name(at));
                        if !name.is_empty() {
                            out.push((ty.clone(), name, line));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // A Go package gives its plain functions and values under its name.
    if side.lang == Lang::Go && !side.package.is_empty() {
        for child in tree.children(0) {
            match tree.node(child).kind {
                Kind::Function if !tree.node(child).is(flag::METHOD) => {
                    let name = last_seg(&member_word(side.lang, tree.name(child)));
                    if !name.is_empty() {
                        let node = tree.node(child);
                        let text = side.source.get(node.start as usize..node.end as usize).unwrap_or("");
                        let at = text::words(text).find(|(_, w)| last_seg(&member_word(side.lang, w)) == name).map_or(node.start, |(off, _)| node.start + off as u32);
                        out.push((side.package.clone(), name, side.line(at)));
                    }
                }
                Kind::Let | Kind::Assign => {
                    let mut names = Vec::new();
                    for target in tree.with_role(child, Role::Target) {
                        targets(tree, target, &mut names);
                    }
                    for at in names {
                        let line = side.line(tree.node(at).start);
                        let name = member_word(side.lang, tree.name(at));
                        if !name.is_empty() {
                            out.push((side.package.clone(), name, line));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Members told by the declarations: `T.m` in a path, and the cases of an enumeration.
fn decl_members(side: &Side) -> Vec<(String, String, u32)> {
    let mut out: Vec<(String, String, u32)> = Vec::new();
    for decl in &side.facts.decls {
        if matches!(decl.kind, "function" | "constant") {
            let segs: Vec<&str> = decl.path.split('.').collect();
            if segs.len() >= 2 {
                out.push((last_seg(segs[segs.len() - 2]), last_seg(segs[segs.len() - 1]), decl.line));
            }
        }
        if matches!(decl.kind, "class" | "type") {
            for case in decl.cases.iter().chain(&decl.also) {
                out.push((member_word(side.lang, &decl.name), member_word(side.lang, case), decl.line));
            }
        }
    }
    out
}

/// What a file gives as `T.m`: declarations, fields in a class, and writes to `T.m`.
fn given_of(side: &Side) -> Vec<(String, String)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String)> = Vec::new();
    for (ty, name, _) in tree_members(side).into_iter().chain(decl_members(side)) {
        if !ty.is_empty() && !name.is_empty() {
            out.push((ty, name));
        }
    }
    for id in 0..tree.nodes.len() as NodeId {
        if !matches!(tree.node(id).kind, Kind::Let | Kind::Assign) {
            continue;
        }
        for target in tree.with_role(id, Role::Target) {
            if tree.node(target).kind != Kind::Member {
                continue;
            }
            let Some(object) = tree.child(target, Role::Object) else { continue };
            let Some(seg) = type_segment(tree, object) else { continue };
            let seg = member_word(side.lang, &seg);
            let name = member_word(side.lang, tree.name(target));
            if !seg.is_empty() && !name.is_empty() {
                out.push((seg, name));
            }
        }
    }
    out
}

/// One type as a file now declares it, or adds to it.
struct TypeNow {
    name: String,
    bases: Vec<String>,
    declaration: bool,
    partial: bool,
    dynamic: bool,
}

/// Types of a file, with what an `impl` or an extension adds told apart by `declaration`.
fn types_of(side: &Side) -> Vec<TypeNow> {
    let tree = &side.tree;
    let mut ops: HashMap<(u32, u32), Op> = HashMap::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind == Kind::Class {
            ops.insert((node.start, node.end), node.op);
        }
    }
    let mut out: Vec<TypeNow> = Vec::new();
    for decl in &side.facts.decls {
        if !matches!(decl.kind, "class" | "type") {
            continue;
        }
        let name = bare(side.lang, &decl.name).to_owned();
        if name.is_empty() {
            continue;
        }
        let op = ops.get(&decl.span).copied().unwrap_or(Op::None);
        if op == Op::Namespace {
            continue;
        }
        let head_end = decl.span.1.min(decl.span.0 + 400);
        let head = side.source.get(decl.span.0 as usize..head_end as usize).unwrap_or("");
        let head = head.split('{').next().unwrap_or(head);
        let partial = text::words(head).any(|(_, w)| w == "partial");
        let whole = side.source.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or("");
        out.push(TypeNow {
            name,
            bases: decl.bases.iter().map(|b| member_word(side.lang, b)).collect(),
            declaration: op != Op::Impl,
            partial,
            dynamic: whole.contains("macro_rules") || macro_in_body(tree, decl.span),
        });
    }
    // A Go package and a Ruby module give members though no type declares them here.
    if side.lang == Lang::Go && !side.package.is_empty() {
        out.push(TypeNow { name: side.package.clone(), bases: Vec::new(), declaration: true, partial: true, dynamic: false });
    }
    if side.lang == Lang::Ruby {
        for id in 0..tree.nodes.len() as NodeId {
            let node = tree.node(id);
            if node.kind == Kind::Class && node.op == Op::Namespace {
                let name = last_seg(tree.name(id));
                if !name.is_empty() {
                    out.push(TypeNow { name, bases: Vec::new(), declaration: true, partial: true, dynamic: false });
                }
            }
        }
    }
    out
}

/// Whether the body of the class at `span` holds a macro call of its own.
fn macro_in_body(tree: &Tree, span: (u32, u32)) -> bool {
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind != Kind::Class || (node.start, node.end) != span {
            continue;
        }
        for child in tree.children(id) {
            let part = tree.node(child);
            if part.kind == Kind::Block && part.role == Role::Body {
                for inner in tree.children(child) {
                    let inner = tree.node(inner);
                    if inner.is(flag::MACRO) || inner.kind == Kind::Call {
                        return true;
                    }
                }
            } else if part.is(flag::MACRO) {
                return true;
            }
        }
    }
    false
}

/// Writes `T.name` in a file: the type, the member, the line, and as written.
fn member_uses_of(side: &Side) -> Vec<(String, String, u32, String)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String, u32, String)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind != Kind::Member || matches!(node.role, Role::Target | Role::Type) {
            continue;
        }
        if above(tree, &side.parents, id, |k| matches!(k, Kind::Import | Kind::ScopeDecl | Kind::Label), |r| matches!(r, Role::Target | Role::Pattern)) {
            continue;
        }
        let member = member_word(side.lang, tree.name(id));
        if member.is_empty() || member == "_" {
            continue;
        }
        let Some(object) = tree.child(id, Role::Object) else { continue };
        let Some(raw) = type_segment(tree, object) else { continue };
        let seg = member_word(side.lang, &raw);
        if seg.is_empty() || seg == "_" {
            continue;
        }
        let typed_here = side.top.contains_key(&seg) || side.facts.decls.iter().any(|d| matches!(d.kind, "class" | "type") && bare(side.lang, &d.name) == seg);
        if side.bound.contains(&seg) && !typed_here {
            continue;
        }
        if side.imports.iter().any(|r| r.local == seg && r.original != seg && r.original != "*" && !r.original.is_empty()) {
            continue;
        }
        let slice = side.source.get(tree.node(object).start as usize..node.end as usize).unwrap_or("");
        let sep = if slice.contains("::") { "::" } else { "." };
        out.push((seg.clone(), member.clone(), side.line(node.start), format!("{seg}{sep}{member}")));
    }
    out
}

/// The type `id` stands in: the nearest class around it, its own name as
/// `impl T` writes it when the class itself has none.
fn enclosing_type(tree: &Tree, parents: &[NodeId], mut id: NodeId) -> Option<String> {
    while let Some(&parent) = parents.get(id as usize) {
        if parent == u32::MAX {
            return None;
        }
        let node = tree.node(parent);
        if node.kind == Kind::Class && node.op != Op::Namespace {
            let mut ty = last_seg(tree.name(parent));
            if ty.is_empty() {
                if let Some(t) = tree.child(parent, Role::Type) {
                    ty = last_seg(tree.name(t));
                }
            }
            return (!ty.is_empty()).then_some(ty);
        }
        id = parent;
    }
    None
}

/// Calls to a member from inside its own type: bare in Java and C#, `this.`
/// there and in Kotlin, `$this->`, `self::` and `static::` in PHP, `self.` and
/// `Self::` in Rust. Their type, their member, their line, and as written.
fn inner_uses_of(side: &Side) -> Vec<(String, String, u32, String)> {
    let tree = &side.tree;
    let lang = side.lang;
    if !matches!(lang, Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::Php | Lang::Rust) {
        return Vec::new();
    }
    let mut out: Vec<(String, String, u32, String)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::Call {
            continue;
        }
        let Some(callee) = tree.child(id, Role::Callee) else { continue };
        let (member, written) = match tree.node(callee).kind {
            Kind::Name if matches!(lang, Lang::Java | Lang::Kotlin | Lang::CSharp) => {
                let member = member_word(lang, tree.name(callee));
                if member.is_empty() || member == "_" || side.bound.contains(&member) {
                    continue;
                }
                (member.clone(), member)
            }
            Kind::Member => {
                let Some(object) = tree.child(callee, Role::Object) else { continue };
                let obj = match tree.node(object).kind {
                    Kind::This | Kind::Name => {
                        let named = tree.name(object);
                        let text = if named.is_empty() { side.source.get(tree.node(object).start as usize..tree.node(object).end as usize).unwrap_or("") } else { named };
                        bare(lang, text).to_owned()
                    }
                    Kind::Type => last_seg(tree.name(object)),
                    _ => continue,
                };
                let own = match lang {
                    Lang::Java | Lang::Kotlin | Lang::CSharp => obj == "this",
                    Lang::Php => matches!(obj.as_str(), "this" | "self" | "static"),
                    _ => matches!(obj.as_str(), "self" | "Self"),
                };
                if !own {
                    continue;
                }
                let member = member_word(lang, tree.name(callee));
                if member.is_empty() || member == "_" {
                    continue;
                }
                let slice = side.source.get(tree.node(object).start as usize..tree.node(callee).end as usize).unwrap_or("");
                (member, slice.to_owned())
            }
            _ => continue,
        };
        let Some(ty) = enclosing_type(tree, &side.parents, callee) else { continue };
        out.push((ty, member, side.line(tree.node(id).start), written));
    }
    out
}

/// Whether a member use only asks whether the member is there: a condition,
/// a comparison, a `not`, or under `typeof`. A call is not such a use.
fn guarded_member(side: &Side, id: NodeId) -> bool {
    let tree = &side.tree;
    let mut cur = id;
    while let Some(&parent) = side.parents.get(cur as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = tree.node(parent);
        let role = tree.node(cur).role;
        if node.kind == Kind::Unary && node.op == Op::TypeOf {
            return true;
        }
        if node.kind == Kind::Call && role == Role::Callee {
            return false;
        }
        if matches!(node.kind, Kind::If | Kind::Loop) && role == Role::Cond {
            return true;
        }
        if node.kind == Kind::Binary && (node.op.compares() || matches!(node.op, Op::And | Op::Or | Op::Nullish)) {
            return true;
        }
        if node.kind == Kind::Unary && node.op == Op::Not {
            return true;
        }
        cur = parent;
    }
    false
}

/// The type of a receiver, when the code writes it surely: the type around
/// `self`, the type made in place, or the written type of its binding.
fn receiver_type(side: &Side, object: NodeId) -> Option<String> {
    let tree = &side.tree;
    let node = tree.node(object);
    let written = match node.kind {
        Kind::This => enclosing_type(tree, &side.parents, object),
        Kind::Call => read::made_type(tree, &side.source, object),
        Kind::Name => {
            let word = tree.name(object);
            let name = bare(side.lang, word);
            if matches!(name, "self" | "this" | "Self" | "static") {
                enclosing_type(tree, &side.parents, object)
            } else if !word.contains(['.', ':']) {
                read::typed_at(&side.facts.typed, name, node.start)
            } else {
                None
            }
        }
        Kind::Type => {
            let word = last_seg(tree.name(object));
            if word == "Self" {
                enclosing_type(tree, &side.parents, object)
            } else {
                (!word.is_empty()).then_some(word)
            }
        }
        _ => None,
    };
    written.map(|ty| last_seg(&ty)).filter(|ty| !ty.is_empty())
}

/// Writes `value.member` where the type of `value` is written surely: their
/// type, the member, the line, and as written.
fn typed_uses_of(side: &Side) -> Vec<(String, String, u32, String)> {
    let tree = &side.tree;
    let lang = side.lang;
    if !matches!(lang, Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::Php | Lang::Rust | Lang::Swift | Lang::Python | Lang::TypeScript) {
        return Vec::new();
    }
    let mut out: Vec<(String, String, u32, String)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind != Kind::Member || matches!(node.role, Role::Target | Role::Type) {
            continue;
        }
        if node.is(flag::OPTIONAL) {
            continue;
        }
        let parent = side.parents.get(id as usize).copied().unwrap_or(u32::MAX);
        if parent != u32::MAX && tree.node(parent).is(flag::OPTIONAL) {
            continue;
        }
        if above(tree, &side.parents, id, |k| matches!(k, Kind::Import | Kind::ScopeDecl | Kind::Label), |r| matches!(r, Role::Target | Role::Pattern)) {
            continue;
        }
        if guarded_member(side, id) {
            continue;
        }
        let member = member_word(lang, tree.name(id));
        if member.is_empty() || member == "_" {
            continue;
        }
        let Some(object) = tree.child(id, Role::Object) else { continue };
        let Some(ty) = receiver_type(side, object) else { continue };
        let slice = side.source.get(tree.node(object).start as usize..node.end as usize).unwrap_or("");
        out.push((ty, member, side.line(node.start), slice.to_owned()));
    }
    out
}

/// Paths of the crate called as values: `util::beta(3)`, `crate::a::beta(3)`.
/// The path dotted, the member, the line, and as written.
fn path_uses_of(side: &Side) -> Vec<(String, String, u32, String)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String, u32, String)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind != Kind::Member || matches!(node.role, Role::Target | Role::Type) {
            continue;
        }
        if above(tree, &side.parents, id, |k| matches!(k, Kind::Import | Kind::ScopeDecl | Kind::Label), |r| matches!(r, Role::Target | Role::Pattern)) {
            continue;
        }
        let member = member_word(side.lang, tree.name(id));
        if member.is_empty() || member == "_" {
            continue;
        }
        let Some(object) = tree.child(id, Role::Object) else { continue };
        let Some(raw) = type_segment(tree, object) else { continue };
        let seg = member_word(side.lang, &raw);
        if seg.is_empty() || seg == "_" {
            continue;
        }
        let typed_here = side.top.contains_key(&seg) || side.facts.decls.iter().any(|d| matches!(d.kind, "class" | "type") && bare(side.lang, &d.name) == seg);
        if side.bound.contains(&seg) && !typed_here {
            continue;
        }
        if side.imports.iter().any(|r| r.local == seg && r.original != seg && r.original != "*" && !r.original.is_empty()) {
            continue;
        }
        let whole = side.source.get(tree.node(object).start as usize..node.end as usize).unwrap_or("").to_owned();
        let object_text = side.source.get(tree.node(object).start as usize..tree.node(object).end as usize).unwrap_or("").replace("::", ".");
        out.push((object_text, member, side.line(node.start), whole));
    }
    out
}

/// Macros a tree holds: `#define NAME value` as a `Let`, `#define NAME(x)` as a function.
fn tree_macros(side: &Side) -> Vec<(String, u32)> {
    let tree = &side.tree;
    let mut out: Vec<(String, u32)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind == Kind::Class && node.op == Op::Alias {
            let text = side.source.get(node.start as usize..node.end as usize).unwrap_or("");
            if text.trim_start().starts_with("#define") {
                let name = last_seg(tree.name(id));
                if !name.is_empty() {
                    out.push((name, side.line(node.start)));
                }
            }
            continue;
        }
        if !node.is(flag::MACRO) {
            continue;
        }
        match node.kind {
            Kind::Function => {
                let name = tree.name(id).to_owned();
                if !name.is_empty() {
                    out.push((name, side.line(node.start)));
                }
            }
            Kind::Let => {
                let mut names = Vec::new();
                for target in tree.with_role(id, Role::Target) {
                    targets(tree, target, &mut names);
                }
                for name in names {
                    out.push((tree.name(name).to_owned(), side.line(tree.node(name).start)));
                }
            }
            _ => {}
        }
    }
    out
}

/// Names `#define` writes in a text, comments blanked: a reading too wide is safe here.
fn defined_text(source: &str, lang: Lang) -> HashSet<String> {
    let mut bytes = source.as_bytes().to_vec();
    for (from, to) in read::comments(lang, source) {
        let end = bytes.len();
        for b in &mut bytes[from.min(end)..to.min(end)] {
            *b = b' ';
        }
    }
    let clean = String::from_utf8_lossy(&bytes);
    let mut out: HashSet<String> = HashSet::new();
    for line in clean.lines() {
        let Some(rest) = line.trim_start().strip_prefix('#') else { continue };
        let Some(rest) = rest.trim_start().strip_prefix("define") else { continue };
        if rest.starts_with(text::is_word) {
            continue;
        }
        let name: String = rest.trim_start().chars().take_while(|c| text::is_word(*c)).collect();
        if name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            out.insert(name);
        }
    }
    out
}

/// Every name a file defines as a macro, by its tree and by its text.
fn macros_of(side: &Side) -> HashSet<String> {
    let mut out: HashSet<String> = tree_macros(side).into_iter().map(|(name, _)| name).collect();
    if matches!(side.lang, Lang::C | Lang::Cpp) {
        out.extend(defined_text(&side.source, side.lang));
    }
    out
}

/// Names `-DNAME` writes in the build files of a project.
fn build_defines(root: &Path, names: &[String]) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for path in names {
        let file = path.rsplit('/').next().unwrap_or(path);
        if !(file == "Makefile" || file == "CMakeLists.txt" || file == "meson.build" || file.ends_with(".cmake") || file.ends_with(".mk")) {
            continue;
        }
        let Ok(source) = files::text(&root.join(path)) else { continue };
        let bytes = source.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'-' && bytes[i + 1] == b'D' {
                let start = i + 2;
                let mut end = start;
                while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                    end += 1;
                }
                if end > start && (bytes[start].is_ascii_alphabetic() || bytes[start] == b'_') {
                    out.insert(source[start..end].to_owned());
                }
                i = end.max(i + 1);
            } else {
                i += 1;
            }
        }
    }
    out
}

/// Whether a text writes `#include` of one of `targets`, by base name.
fn textually_includes(source: &str, targets: &HashSet<String>) -> bool {
    if targets.is_empty() {
        return false;
    }
    for line in source.lines() {
        let Some(rest) = line.trim_start().strip_prefix('#') else { continue };
        let Some(rest) = rest.trim_start().strip_prefix("include") else { continue };
        if rest.starts_with(text::is_word) {
            continue;
        }
        if targets.iter().any(|t| rest.contains(t.as_str())) {
            return true;
        }
    }
    false
}

/// The path an `#include` of `importer` names, made plain.
fn resolved_include(importer: &str, module: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !module.starts_with('/') {
        parts.extend(folder(importer).split('/').filter(|p| !p.is_empty()));
    }
    for part in module.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// Whether a file with these modules includes `target` itself.
fn includes_target(importer: &str, modules: &[String], target: &str) -> bool {
    modules.iter().any(|m| resolved_include(importer, m) == target)
}

/// Whether the extension of `path` is one of C and C++.
fn is_c_file(path: &str) -> bool {
    matches!(path.rsplit('.').next(), Some("c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "tcc" | "inc" | "inl"))
}

/// Names of the program itself, and what its prelude gives.
fn builtin(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Python => &[
            "abs", "all", "any", "ascii", "bin", "bool", "bytearray", "bytes", "callable", "chr", "classmethod", "compile", "complex", "delattr", "dict", "dir", "divmod", "enumerate", "eval", "exec", "filter", "float", "format", "getattr", "globals", "hasattr", "hash", "help", "hex", "id", "input", "int", "isinstance", "issubclass", "iter", "len", "list", "locals", "map", "max", "memoryview", "min", "next", "object", "oct", "open", "ord", "pow", "print", "property", "range", "repr", "reversed", "round", "set", "setattr", "slice", "sorted", "staticmethod", "str", "sum", "super", "tuple", "type", "vars", "zip",
            "__import__",
        ],
        Lang::JavaScript | Lang::TypeScript => &[
            "globalThis", "window", "document", "console", "Math", "JSON", "Object", "Array", "String", "Number", "Boolean", "Promise", "Error", "TypeError", "RangeError", "SyntaxError", "ReferenceError", "setTimeout", "setInterval", "clearTimeout", "clearInterval", "queueMicrotask", "fetch", "undefined", "NaN", "Infinity", "parseInt", "parseFloat", "isNaN", "isFinite", "encodeURIComponent", "decodeURIComponent", "encodeURI", "decodeURI", "Map", "Set", "WeakMap", "WeakSet", "Symbol", "BigInt", "Date", "RegExp", "Reflect", "Proxy", "ArrayBuffer", "Uint8Array", "Int8Array", "Int16Array", "Int32Array", "Uint16Array", "Uint32Array", "Float32Array", "Float64Array", "require", "module", "exports", "process", "Buffer", "__dirname", "__filename",
        ],
        Lang::Rust => &[
            "Some", "None", "Ok", "Err", "Option", "Result", "Vec", "String", "Box", "bool", "char", "str", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "Clone", "Copy", "Debug", "Default", "Drop", "Fn", "FnMut", "FnOnce", "Sized", "Send", "Sync", "Unpin", "ToString", "ToOwned", "PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Iterator", "IntoIterator", "Display", "println", "eprintln", "print", "eprint", "format", "vec", "panic", "todo", "unimplemented", "unreachable", "assert", "assert_eq", "assert_ne", "debug_assert", "debug_assert_eq", "debug_assert_ne", "dbg", "cfg", "concat", "env", "line", "file", "column", "module_path", "stringify", "matches", "include", "include_str", "include_bytes",
        ],
        Lang::Go => &["append", "cap", "clear", "close", "complex", "copy", "delete", "imag", "len", "make", "max", "min", "new", "panic", "print", "println", "real", "recover", "comparable", "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32", "uint64", "uintptr", "float32", "float64", "string", "bool", "byte", "rune", "error", "any"],
        Lang::Ruby => &["puts", "print", "p", "require", "require_relative", "raise", "lambda", "proc", "attr_accessor", "attr_reader", "attr_writer", "Float", "Integer", "String", "Array", "Hash", "Object", "Kernel", "true", "false", "nil", "self"],
        _ => &[],
    }
}

/// Builtin names of Python the short list above omits: its exceptions.
const MORE_BUILTINS: &[&str] = &[
    "None", "True", "False", "Ellipsis", "NotImplemented", "aiter", "anext", "breakpoint", "copyright", "credits", "exit", "quit", "frozenset", "StopAsyncIteration", "EncodingWarning", "EnvironmentError", "IOError", "WindowsError", "ArithmeticError", "AssertionError", "AttributeError", "BaseException", "BaseExceptionGroup", "BlockingIOError", "BrokenPipeError", "BufferError", "BytesWarning", "ChildProcessError", "ConnectionAbortedError", "ConnectionError", "ConnectionRefusedError", "ConnectionResetError", "DeprecationWarning", "EOFError", "Exception", "ExceptionGroup", "FileExistsError", "FileNotFoundError", "FloatingPointError", "FutureWarning", "GeneratorExit", "ImportError", "ImportWarning", "IndentationError", "IndexError", "InterruptedError", "IsADirectoryError", "KeyError", "KeyboardInterrupt", "LookupError", "MemoryError", "ModuleNotFoundError", "NameError", "NotADirectoryError", "NotImplementedError", "OSError", "OverflowError", "PendingDeprecationWarning", "PermissionError", "ProcessLookupError", "RecursionError", "ReferenceError", "ResourceWarning", "RuntimeError", "RuntimeWarning", "StopIteration", "SyntaxError", "SyntaxWarning", "SystemError", "SystemExit", "TabError", "TimeoutError", "TypeError", "UnboundLocalError", "UnicodeDecodeError", "UnicodeEncodeError", "UnicodeError", "UnicodeTranslateError", "UnicodeWarning", "UserWarning", "ValueError", "Warning", "ZeroDivisionError",
];

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

fn is_header(path: &str) -> bool {
    matches!(path.rsplit('.').next(), Some("h" | "hh" | "hpp" | "hxx" | "h++" | "inl" | "tcc" | "inc"))
}

/// The one project file a module path of Python names, if it names one surely.
pub(crate) fn python_file(importer: &str, module: &str, names: &HashSet<String>) -> Option<String> {
    let dots = module.bytes().take_while(|b| *b == b'.').count();
    let rest: Vec<&str> = module[dots..].split('.').filter(|s| !s.is_empty()).collect();
    let mut parts: Vec<&str> = folder(importer).split('/').filter(|s| !s.is_empty()).collect();
    if dots > 0 {
        let keep = parts.len().saturating_sub(dots - 1);
        parts.truncate(keep);
    } else {
        parts.clear();
    }
    let mut cand: Vec<&str> = parts;
    cand.extend(rest.iter().copied());
    let here = cand.join("/");
    let file = if here.is_empty() { "__init__.py".to_owned() } else { format!("{here}.py") };
    let init = if here.is_empty() { "__init__.py".to_owned() } else { format!("{here}/__init__.py") };
    let found: Vec<&str> = [file.as_str(), init.as_str()].into_iter().filter(|c| names.contains(*c)).collect();
    if found.len() == 1 {
        return Some(found[0].to_owned());
    }
    if rest.is_empty() || found.len() > 1 {
        return None;
    }
    let suffix = rest.join("/");
    let hits: Vec<&String> = names
        .iter()
        .filter(|p| **p == format!("{suffix}.py") || p.ends_with(&format!("/{suffix}.py")) || **p == format!("{suffix}/__init__.py") || p.ends_with(&format!("/{suffix}/__init__.py")))
        .collect();
    (hits.len() == 1).then(|| hits[0].clone())
}

/// The one project file a relative path of TypeScript or JavaScript names.
fn script_file(importer: &str, module: &str, names: &HashSet<String>) -> Option<String> {
    if !module.starts_with("./") && !module.starts_with("../") {
        return None;
    }
    let mut parts: Vec<&str> = folder(importer).split('/').filter(|s| !s.is_empty()).collect();
    for part in module.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let base = parts.join("/");
    const EXTS: [&str; 9] = [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".d.ts"];
    let mut cand = vec![base.clone()];
    cand.extend(EXTS.iter().map(|e| format!("{base}{e}")));
    cand.extend(EXTS.iter().map(|e| format!("{base}/index{e}")));
    // TypeScript imports a module by the name its script will have: `./util.js` is `util.ts`.
    for (script, types) in [(".js", &[".ts", ".tsx"][..]), (".jsx", &[".tsx"]), (".mjs", &[".mts"]), (".cjs", &[".cts"])] {
        if let Some(stem) = base.strip_suffix(script) {
            cand.extend(types.iter().map(|t| format!("{stem}{t}")));
        }
    }
    cand.into_iter().find(|c| names.contains(c))
}

/// The module a Rust file stands in, from its crate's `src`.
fn rust_module(path: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = path.split('/').collect();
    let src = parts.iter().rposition(|p| *p == "src")?;
    let rest = &parts[src + 1..];
    if rest.is_empty() {
        return None;
    }
    let (dirs, file) = rest.split_at(rest.len() - 1);
    let mut out: Vec<String> = dirs.iter().map(|s| (*s).to_owned()).collect();
    match file.first().and_then(|f| f.split('.').next()) {
        Some("lib" | "main" | "mod") | None => {}
        Some(stem) => out.push(stem.to_owned()),
    }
    Some(out)
}

/// The one project file a `crate::`, `super::` or `self::` path names.
fn rust_file(importer: &str, module: &str, names: &HashSet<String>) -> Option<String> {
    let segs: Vec<&str> = module.split('.').filter(|s| !s.is_empty()).collect();
    // A plain path of the crate: the module file in this folder, when known.
    if !matches!(segs.first().copied(), Some("crate" | "self" | "super")) {
        let joined = segs.join("/");
        let here = folder(importer);
        let at = |end: &str| if here.is_empty() { end.to_owned() } else { format!("{here}/{end}") };
        let hits: Vec<&String> = names.iter().filter(|p| **p == at(&format!("{joined}.rs")) || **p == at(&format!("{joined}/mod.rs"))).collect();
        return (hits.len() == 1).then(|| hits[0].clone());
    }
    let target: Vec<String> = match segs.first().copied() {
        Some("crate") => segs[1..].iter().map(|s| (*s).to_owned()).collect(),
        Some("self") => {
            let mut out = rust_module(importer)?;
            out.extend(segs[1..].iter().map(|s| (*s).to_owned()));
            out
        }
        Some("super") => {
            let mut out = rust_module(importer)?;
            let supers = segs.iter().take_while(|s| **s == "super").count();
            for _ in 0..supers {
                out.pop();
            }
            out.extend(segs[supers..].iter().map(|s| (*s).to_owned()));
            out
        }
        _ => return None,
    };
    if target.is_empty() {
        let roots: Vec<&String> = names.iter().filter(|p| **p == "src/lib.rs" || **p == "src/main.rs" || p.ends_with("/src/lib.rs") || p.ends_with("/src/main.rs")).collect();
        return (roots.len() == 1).then(|| roots[0].clone());
    }
    let joined = target.join("/");
    let hits: Vec<&String> = names
        .iter()
        .filter(|p| **p == format!("{joined}.rs") || p.ends_with(&format!("/{joined}.rs")) || **p == format!("{joined}/mod.rs") || p.ends_with(&format!("/{joined}/mod.rs")))
        .collect();
    (hits.len() == 1).then(|| hits[0].clone())
}

/// The one project file a dotted Java or Kotlin path names.
fn jvm_file(module: &str, names: &HashSet<String>) -> Option<String> {
    let rel = module.replace('.', "/");
    let parent = rel.rsplit_once('/').map(|(d, _)| d.to_owned());
    let mut hits: Vec<&String> = Vec::new();
    for stem in std::iter::once(rel.clone()).chain(parent) {
        for ext in [".java", ".kt"] {
            let file = format!("{stem}{ext}");
            hits.extend(names.iter().filter(|p| **p == file || p.ends_with(&format!("/{file}"))));
        }
        if !hits.is_empty() {
            break;
        }
    }
    (hits.len() == 1).then(|| hits[0].clone())
}

/// Whether `module`, ending in a type, names that type in `target`: by its
/// path, or by the package or namespace `target` now declares.
fn static_target(module: &str, target: &str, ty: &str, now_sides: &HashMap<&str, &Side>, names: &HashSet<String>) -> bool {
    if jvm_file(module, names).as_deref() == Some(target) {
        return true;
    }
    let Some(side) = now_sides.get(target).copied() else { return false };
    if !side.facts.decls.iter().any(|d| matches!(d.kind, "class" | "type") && bare(side.lang, &d.name) == ty) {
        return false;
    }
    let prefix = module.rsplit_once('.').map_or("", |(p, _)| p);
    let qualifier = if !side.package.is_empty() { &side.package } else { &side.namespace };
    !prefix.is_empty() && qualifier.as_str() == prefix.replace('\\', ".").as_str()
}

/// What a file of the project now declares, imports and gives as a global.
struct Now {
    path: String,
    lang: Option<Lang>,
    package: String,
    imports: Vec<ImportRec>,
    top_decls: Vec<(String, u32)>,
    any_decls: Vec<String>,
    globals: HashSet<String>,
    types: Vec<TypeNow>,
    given: Vec<(String, String)>,
    member_uses: Vec<(String, String, u32, String)>,
    typed_uses: Vec<(String, String, u32, String)>,
    ext: Vec<(String, String)>,
    indexed: HashSet<String>,
    interfaces: HashSet<String>,
    ambient: bool,
    derived: HashSet<String>,
    inner_uses: Vec<(String, String, u32, String)>,
    path_uses: Vec<(String, String, u32, String)>,
    macros: HashSet<String>,
    more_names: HashSet<String>,
    modules: Vec<String>,
    bare_uses: Vec<(String, u32)>,
}

fn now_of(side: &Side, rich: bool) -> Now {
    Now {
        path: side.path.clone(),
        lang: Some(side.lang),
        package: side.package.clone(),
        imports: side.imports.clone(),
        top_decls: side
            .facts
            .decls
            .iter()
            .filter(|d| d.parent == read::NONE && seen_outside(side, d))
            .map(|d| (bare(side.lang, &d.name).to_owned(), d.line))
            .collect(),
        any_decls: side.facts.decls.iter().map(|d| bare(side.lang, &d.name).to_owned()).collect(),
        globals: side.globals.clone(),
        types: if rich { types_of(side) } else { Vec::new() },
        given: if rich { given_of(side) } else { Vec::new() },
        member_uses: if rich { member_uses_of(side) } else { Vec::new() },
        typed_uses: if rich { typed_uses_of(side) } else { Vec::new() },
        ext: if rich { ext_of(side) } else { Vec::new() },
        indexed: if rich { indexed_of(side) } else { HashSet::new() },
        interfaces: if rich { interfaces_of(side) } else { HashSet::new() },
        ambient: rich && side.source.contains("declare module"),
        derived: if rich { derived_of(side) } else { HashSet::new() },
        inner_uses: if rich { inner_uses_of(side) } else { Vec::new() },
        path_uses: if rich && side.lang == Lang::Rust { path_uses_of(side) } else { Vec::new() },
        macros: if rich { macros_of(side) } else { HashSet::new() },
        more_names: if rich { side.facts.decls.iter().flat_map(|d| d.cases.iter().chain(&d.also).map(|c| member_word(side.lang, c))).collect() } else { HashSet::new() },
        modules: if rich { side.facts.modules.clone() } else { Vec::new() },
        bare_uses: if rich && side.lang.family() == Lang::C { occurrences(side).into_iter().flat_map(|(name, lines)| lines.into_iter().map(move |line| (name.clone(), line))).collect() } else { Vec::new() },
    }
}

struct Prelim {
    path: String,
    line: u32,
    name: String,
    imported: bool,
    lang: Lang,
    declared_line: Option<u32>,
}

struct Gone {
    target: String,
    name: String,
    was: String,
    lang: Lang,
}

/// A member a change took out of a type: `Type.name`, and where it was.
#[derive(Clone)]
struct GoneMember {
    target: String,
    ty: String,
    name: String,
    was: String,
    lang: Lang,
}

/// A macro a change took out of a C or C++ file.
#[derive(Clone)]
struct GoneMacro {
    target: String,
    name: String,
    was: String,
}

/// What sends a file of the project to be read whole: a pass over its words
/// costs a tenth of its tree.
struct Seek<'a> {
    /// Names lost where they were used: who declares them now?
    used: HashSet<&'a str>,
    /// Names a file offers no more, with the word its importers must write:
    /// the file's own name, or none when they may write another.
    left: HashMap<&'a str, Vec<Option<&'a str>>>,
    stems: HashSet<&'a str>,
    /// Types a member was taken out of: only a file that names one may hold the rest.
    types: HashSet<&'a str>,
    /// Macros a change took out: only a file that names one matters here.
    macros: HashSet<&'a str>,
}

impl<'a> Seek<'a> {
    fn new(used: &'a [Prelim], gone: &'a [Gone], members: &'a [GoneMember], macros: &'a [GoneMacro]) -> Self {
        let mut left: HashMap<&str, Vec<Option<&str>>> = HashMap::new();
        for g in gone {
            let file = g.target.rsplit('/').next().unwrap_or("");
            let stem = text::words(file).next().map(|(_, w)| w).filter(|w| !matches!(*w, "index" | "mod" | "lib" | "main" | "__init__"));
            left.entry(g.name.as_str()).or_default().push(stem);
        }
        let stems = left.values().flatten().flatten().copied().collect();
        Seek {
            used: used.iter().map(|p| p.name.as_str()).collect(),
            left,
            stems,
            types: members.iter().map(|m| m.ty.as_str()).collect(),
            macros: macros.iter().map(|m| m.name.as_str()).collect(),
        }
    }

    /// May this file declare one of the names, or import one from where it was?
    fn speaks(&self, path: &str, source: &str) -> bool {
        let end = path.rsplit('.').next().unwrap_or("");
        let js = matches!(end, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts");
        // Elsewhere a whole folder or package shares its names: the word is enough.
        let imports = matches!(end, "py" | "pyi" | "rs") || js && !source.contains("declare global");
        // A star may reach the name through modules it never names itself.
        if !self.left.is_empty() && matches!(end, "py" | "pyi") && source.contains("import *") {
            return true;
        }
        let (mut names, mut stems): (Vec<&str>, HashSet<&str>) = Default::default();
        for (at, word) in text::words(source) {
            let word = word.trim_end_matches(['!', '?']);
            if self.types.contains(word) || self.macros.contains(word) {
                return true;
            }
            let left = self.left.contains_key(word);
            if (left || self.used.contains(word)) && (!imports || declares(source, at, word.len())) {
                return true;
            }
            if left {
                names.push(word);
            }
            if self.stems.contains(word) {
                stems.insert(word);
            }
        }
        names.iter().any(|n| self.left[n].iter().any(|s| s.is_none_or(|s| stems.contains(s))))
    }
}

/// Does the word at `at` look declared there, in Python, Rust, JavaScript or TypeScript?
fn declares(source: &str, at: usize, len: usize) -> bool {
    const WORDS: [&str; 22] = [
        "fn", "struct", "enum", "trait", "type", "const", "static", "mut", "union", "mod", "macro_rules", "def", "class", "function", "interface", "let", "var", "namespace", "window", "globalThis", "global", "module",
    ];
    let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let before = &source[start..at];
    let after = source[at + len..].trim_start_matches([' ', '\t']);
    let last = before.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '_')).rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next();
    last.is_some_and(|w| WORDS.contains(&w))
        || after.starts_with('=') && !after.starts_with("==")
        || after.starts_with(':')
        || ["const ", "let ", "var "].iter().any(|k| before.contains(k))
        || !before.starts_with([' ', '\t']) && after.starts_with(',') && !before.contains("import")
}

/// Whether a file that must bind its names opens a star, an `include!` or `eval`.
fn opens(side: &Side) -> bool {
    let star = side.imports.iter().any(|r| r.bare_star && (side.lang == Lang::Rust || !r.again));
    star || side.eval || side.lang == Lang::Rust && side.include
}

/// `where` with where the name is now, when exactly one file that a file of
/// `lang` could import declares it now.
fn with_now(was: &str, name: &str, top_now: &HashMap<String, Vec<(String, u32, Lang)>>, lang: Lang) -> String {
    let Some(places) = top_now.get(name) else { return was.to_owned() };
    let places: Vec<&(String, u32, Lang)> = places.iter().filter(|p| p.2.family() == lang.family()).collect();
    let paths: BTreeSet<&str> = places.iter().map(|p| p.0.as_str()).collect();
    if paths.len() != 1 {
        return was.to_owned();
    }
    let path = paths.iter().next().expect("one above");
    let line = places.iter().filter(|p| p.0.as_str() == *path).map(|p| p.1).min().unwrap_or(1);
    format!("{was}; now in {path}:{line}")
}

/// Whether `ty` still gives `member`, through itself, its parts or its bases in
/// the project. Nothing when a base is not there, or is told twice.
fn gives_member(all: &[&Now], ty: &str, member: &str, lang: Lang, seen: &HashSet<String>) -> Option<bool> {
    let family = lang.family();
    if all.iter().filter(|f| f.lang.is_some_and(|l| l.family() == family)).any(|f| f.given.iter().any(|(t, m)| t == ty && m == member)) {
        return Some(true);
    }
    if seen.contains(ty) {
        return None;
    }
    let mut decls: Vec<(&Now, &TypeNow)> = Vec::new();
    for f in all.iter().filter(|f| f.lang.is_some_and(|l| l.family() == family)) {
        for t in &f.types {
            if t.declaration && t.name == ty {
                decls.push((*f, t));
            }
        }
    }
    if decls.is_empty() || decls.iter().filter(|(_, t)| !t.partial).count() > 1 {
        return None;
    }
    let mut seen = seen.clone();
    seen.insert(ty.to_owned());
    for (_, t) in &decls {
        for base in &t.bases {
            if crate::frames::plain_for(lang, base) {
                continue;
            }
            match gives_member(all, base, member, lang, &seen) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => return None,
            }
        }
    }
    Some(false)
}

/// Functions that may be called on a type without being declared in it: an
/// extension, written by its first parameter or in its name, as `(type, name)`.
fn ext_of(side: &Side) -> Vec<(String, String)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::Function {
            continue;
        }
        let raw = tree.name(id);
        let name = last_seg(&member_word(side.lang, raw));
        if name.is_empty() || name == "_" {
            continue;
        }
        let segs: Vec<&str> = raw.split(['.', ':']).filter(|s| !s.is_empty()).collect();
        if segs.len() >= 2 {
            let ty = segs[segs.len() - 2];
            if ty.chars().next().is_some_and(char::is_uppercase) {
                out.push((ty.to_owned(), name.clone()));
            }
        }
        let Some(param) = tree.children(id).find(|c| tree.node(*c).kind == Kind::Param) else { continue };
        let Some(ty) = tree.child(param, Role::Type).and_then(|t| read::type_path(tree.name(t))) else { continue };
        let ty = last_seg(&ty);
        if ty.is_empty() || enclosing_type(tree, &side.parents, id).as_deref() == Some(ty.as_str()) {
            continue;
        }
        // An extension receiver is marked in C#, and stands outside any class
        // in Kotlin; a plain first parameter is neither.
        let marked = tree.node(param).is(flag::METHOD);
        let mut cur = id;
        let mut enclosed = false;
        while let Some(&parent) = side.parents.get(cur as usize) {
            if parent == u32::MAX {
                break;
            }
            if tree.node(parent).kind == Kind::Class {
                enclosed = true;
                break;
            }
            cur = parent;
        }
        if (!marked && enclosed) || (!marked && !matches!(side.lang, Lang::Kotlin | Lang::CSharp)) {
            continue;
        }
        out.push((ty, name));
    }
    out
}

/// Whether an alias of TypeScript is made of other types, `A & { b: C }` or
/// `Omit<A, "b">`: what it gives is not read here.
fn composed(text: &str) -> bool {
    let mut depth = 0i32;
    let mut value = None;
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '{' | '(' | '[' | '<' => depth += 1,
            '>' if before == '=' => {}
            '}' | ')' | ']' | '>' => depth -= 1,
            '=' if depth == 0 && value.is_none() => value = Some(at + 1),
            '&' | '|' if depth == 0 && value.is_some() => return true,
            _ => {}
        }
        before = c;
    }
    value.is_some_and(|at| !text[at..].trim_start().starts_with('{'))
}

/// Names of types written with an index signature in this file, or made of others.
fn indexed_of(side: &Side) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for decl in &side.facts.decls {
        if !matches!(decl.kind, "class" | "type") {
            continue;
        }
        let text = side.source.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or("");
        if text.contains("[key") || text.contains("[index") || text.contains('[') && text.contains("]:") || side.lang == Lang::TypeScript && composed(text) {
            out.insert(bare(side.lang, &decl.name).to_owned());
        }
    }
    out
}

/// Names of interfaces written in this file: interface merging may add to a
/// type of the same name what its own declaration does not give.
fn interfaces_of(side: &Side) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for (at, word) in text::words(&side.source) {
        if word != "interface" {
            continue;
        }
        let rest = side.source[at + word.len()..].trim_start();
        let name: String = rest.chars().take_while(|c| text::is_word(*c)).collect();
        if !name.is_empty() {
            out.insert(name);
        }
    }
    out
}

/// Names of types a `derive` stands over in this file.
fn derived_of(side: &Side) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for (at, _) in side.source.match_indices("derive(") {
        let Some(close) = side.source[at..].find(')') else { continue };
        let rest = &side.source[at + close + 1..];
        let mut words = text::words(rest);
        for _ in 0..4 {
            let Some((_, word)) = words.next() else { break };
            if matches!(word, "struct" | "enum" | "union") {
                if let Some((_, name)) = words.next() {
                    out.insert(name.to_owned());
                }
                break;
            }
        }
    }
    out
}

/// Whether `ty` may still get `member` from nowhere this file declares it:
/// an extension, a magic answer, an index signature, a merged interface, an
/// ambient module, or a derive, in the project.
fn member_silenced(all: &[&Now], ty: &str, member: &str, lang: Lang) -> bool {
    let family = lang.family();
    for f in all.iter().filter(|f| f.lang.is_some_and(|l| l.family() == family)) {
        if f.ext.iter().any(|(t, m)| t == ty && m == member) {
            return true;
        }
        if matches!(f.lang, Some(Lang::TypeScript | Lang::JavaScript)) && (f.indexed.contains(ty) || f.interfaces.contains(ty) || f.ambient) {
            return true;
        }
        if lang == Lang::Rust
            && f.derived.contains(ty)
            && matches!(member, "clone" | "clone_from" | "fmt" | "debug" | "default" | "hash" | "eq" | "ne" | "partial_eq" | "partial_ord" | "ord" | "cmp")
        {
            return true;
        }
        if f.given.iter().any(|(t, m)| t == ty && matches!(m.as_str(), "__getattr__" | "__call" | "__callStatic" | "method_missing" | "respond_to_missing")) {
            return true;
        }
    }
    false
}

/// Every base of `ty` in the project, or nothing when any base is not there
/// or a name is declared twice without `partial`.
fn base_chain(all: &[&Now], ty: &str, lang: Lang) -> Option<HashSet<String>> {
    let family = lang.family();
    let mut out: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = vec![ty.to_owned()];
    while let Some(cur) = stack.pop() {
        if !seen.insert(cur.clone()) {
            continue;
        }
        let mut decls: Vec<&TypeNow> = Vec::new();
        for f in all.iter().filter(|f| f.lang.is_some_and(|l| l.family() == family)) {
            for t in &f.types {
                if t.declaration && t.name == cur {
                    decls.push(t);
                }
            }
        }
        if decls.is_empty() || decls.iter().filter(|t| !t.partial).count() > 1 {
            return None;
        }
        for t in decls {
            for base in &t.bases {
                if crate::frames::plain_for(lang, base) {
                    continue;
                }
                out.insert(base.clone());
                if !seen.contains(base) {
                    stack.push(base.clone());
                }
            }
        }
    }
    Some(out)
}

/// The names in an object written after `=`: nothing when the value is not a
/// plain object, or holds a spread or a computed name.
fn js_literal_names(after: &str) -> Option<HashSet<String>> {
    let text = after.trim_start();
    if !text.starts_with('{') {
        return None;
    }
    let mut depth = 0i32;
    let mut end = None;
    for (at, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = &text[1..end?];
    if inner.contains("...") || inner.contains('[') {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut deep = 0i32;
    for c in inner.chars() {
        match c {
            '{' | '(' | '[' => deep += 1,
            '}' | ')' | ']' => deep -= 1,
            ',' if deep == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    parts.push(cur);
    let mut out: HashSet<String> = HashSet::new();
    for part in &parts {
        let key = part.split(':').next().unwrap_or("").trim();
        let key = key.split('(').next().unwrap_or("").trim().trim_matches(['"', '\'']);
        let name: String = key.chars().take_while(|c| text::is_word(*c)).collect();
        if !name.is_empty() {
            out.insert(name);
        }
    }
    Some(out)
}

/// The names a script file is known to give, or nothing when it may give
/// more: a star export, an `Object.assign` on its exports, a spread or a
/// computed name in what it exports whole.
fn js_gives(source: &str) -> Option<HashSet<String>> {
    if source.contains("Object.assign(module.exports")
        || source.contains("Object.assign(exports")
        || source.contains("export *")
        || source.contains("Object.defineProperty(exports")
        || source.contains("Object.defineProperty(module.exports")
    {
        return None;
    }
    let mut out: HashSet<String> = HashSet::new();
    for (at, word) in text::words(source) {
        if word != "exports" {
            continue;
        }
        let rest = source[at + word.len()..].trim_start();
        if let Some(after) = rest.strip_prefix('.') {
            let name: String = after.chars().take_while(|c| text::is_word(*c)).collect();
            let tail = after[name.len()..].trim_start();
            if !name.is_empty() && tail.starts_with('=') && !tail.starts_with("==") {
                out.insert(name);
            }
        } else if let Some(after) = rest.strip_prefix('=') {
            if after.starts_with(['=', '>']) {
                continue;
            }
            out.extend(js_literal_names(after)?);
        }
    }
    // `export { a, b as c }`, on one line or on several.
    for (at, _) in source.match_indices("export") {
        let rest = source[at + "export".len()..].trim_start();
        let rest = rest.strip_prefix("type ").map_or(rest, str::trim_start);
        let Some(inner) = rest.strip_prefix('{') else { continue };
        for item in inner.split('}').next().unwrap_or("").lines().map(|l| l.split("//").next().unwrap_or("")).flat_map(|l| l.split(',')) {
            let item = item.trim().trim_start_matches("type ").trim();
            let name = item.rsplit(" as ").next().unwrap_or(item).trim();
            let name: String = name.chars().take_while(|c| text::is_word(*c)).collect();
            if !name.is_empty() {
                out.insert(name);
            }
        }
    }
    for line in source.lines() {
        let Some(t) = line.trim_start().strip_prefix("export ") else { continue };
        if t.starts_with("default") {
            out.insert("default".into());
            continue;
        }
        if t.starts_with(['{', '*']) {
            continue;
        }
        let words: Vec<&str> = t.split_whitespace().collect();
        if words.len() >= 2 && matches!(words[0], "const" | "let" | "var") {
            // Taken out of an object or a list: the names are not read here.
            if words[1].starts_with(['{', '[']) {
                return None;
            }
            let name: String = words[1].chars().take_while(|c| text::is_word(*c)).collect();
            if !name.is_empty() {
                out.insert(name);
            }
            continue;
        }
        for (at, word) in words.iter().enumerate() {
            if matches!(*word, "function" | "class" | "interface" | "enum" | "type" | "namespace") {
                if let Some(name) = words.get(at + 1) {
                    let name: String = name.chars().take_while(|c| text::is_word(*c)).collect();
                    if !name.is_empty() {
                        out.insert(name);
                    }
                }
                break;
            }
        }
    }
    Some(out)
}

/// The line where a script file gives `name`, when it is written there.
fn js_give_line(source: &str, name: &str) -> u32 {
    let mut plain = 0;
    for (n, line) in source.lines().enumerate() {
        if !text::words(line).any(|(_, w)| w == name) {
            continue;
        }
        if plain == 0 {
            plain = n as u32 + 1;
        }
        if line.contains("export") {
            return n as u32 + 1;
        }
    }
    if plain > 0 { plain } else { 1 }
}

/// Whether a script text writes `module.exports = { … }`.
fn js_commonjs_object(source: &str) -> bool {
    let Some(at) = source.find("module.exports") else { return false };
    let rest = source[at + "module.exports".len()..].trim_start();
    rest.strip_prefix('=').is_some_and(|after| after.trim_start().starts_with('{'))
}

/// A name bound in Python to a module: the name used, the module it stands
/// for, and whether it was written with `as` or by a `from` import.
struct PyBind {
    bound: String,
    module: String,
    aliased: bool,
}

/// Modules bound at the top of a Python file, as written.
fn py_bindings(source: &str) -> Vec<PyBind> {
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        if lines.last().is_some_and(|l| l.ends_with('\\')) {
            let last = lines.last_mut().expect("one above");
            last.pop();
            last.push_str(line.trim());
        } else {
            lines.push(line.to_owned());
        }
    }
    let mut out: Vec<PyBind> = Vec::new();
    for line in &lines {
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let text = line.split(" #").next().unwrap_or(line).trim_end();
        if let Some(rest) = text.strip_prefix("import ") {
            for item in rest.split(',') {
                let words: Vec<&str> = item.split_whitespace().collect();
                if words.is_empty() {
                    continue;
                }
                let module = words[0].trim_matches(['(', ')']);
                let aliased = words.len() >= 3 && words[1] == "as";
                let bound = if aliased { words[2].trim_matches(['(', ')']) } else { module.split('.').next().unwrap_or(module) };
                out.push(PyBind { bound: bound.to_owned(), module: module.to_owned(), aliased });
            }
        } else if let Some(rest) = text.strip_prefix("from ") {
            let Some((module, items)) = rest.split_once(" import ") else { continue };
            let module = module.trim();
            for item in items.split(',') {
                let words: Vec<&str> = item.split_whitespace().collect();
                if words.is_empty() {
                    continue;
                }
                let name = words[0].trim_matches(['(', ')']);
                if name.is_empty() || name == "*" {
                    continue;
                }
                let bound = if words.len() >= 3 && words[1] == "as" { words[2].trim_matches(['(', ')']) } else { name };
                let module_for = if module == "." { format!(".{name}") } else { format!("{module}.{name}") };
                out.push(PyBind { bound: bound.to_owned(), module: module_for, aliased: true });
            }
        }
    }
    out
}

/// The names a Python module holds as attributes, or nothing when it may
/// hold more: a star import, a `__getattr__`, or code that makes names.
fn py_namespace(root: &Path, base: &str, path: &str, at_base: bool) -> Option<HashSet<String>> {
    let text = if at_base {
        files::at(root, base, path).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
    } else {
        files::text(&root.join(path)).ok()
    }?;
    let found = side(path, &text)?;
    if found.broken || found.lang != Lang::Python || python_dynamic(&found.source) {
        return None;
    }
    if found.top.contains_key("__getattr__") || found.binds.iter().any(|b| b.scope == 0 && b.name == "__getattr__") {
        return None;
    }
    if found.imports.iter().any(|r| r.bare_star) {
        return None;
    }
    let mut out: HashSet<String> = found.top.keys().cloned().collect();
    out.extend(found.binds.iter().filter(|b| b.scope == 0).map(|b| b.name.clone()));
    Some(out)
}

/// Modules bound in a script file: `(local name, specifier, written default)`.
/// A `require` binds only at the top; an import binds where it stands.
fn js_bindings(side: &Side) -> Vec<(String, String, bool)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String, bool)> = Vec::new();
    for line in side.source.lines() {
        // `const mathlib = require("./mathlib");`, written at the top of the file.
        if let Some((name, spec)) = ["const ", "let ", "var "].iter().find_map(|w| line.strip_prefix(w)).and_then(|rest| rest.split_once('=')).and_then(|(name, value)| Some((name.trim(), value.trim().strip_prefix("require(")?.trim_end_matches([';', ' ']).strip_suffix(')')?))) {
            if let (true, Some(spec)) = (!name.is_empty() && name.chars().all(text::is_word), unquote(spec.trim())) {
                out.push((name.to_owned(), spec, false));
            }
            continue;
        }
        let Some(rest) = line.trim_start().strip_prefix("import ") else { continue };
        let Some(fi) = rest.find(" from ") else { continue };
        let Some(spec) = unquote(rest[fi + 6..].trim_end_matches([';', ' ', '\r'])) else { continue };
        let head = rest[..fi].trim();
        if let Some(name) = head.strip_prefix("* as ") {
            if let Some((_, w)) = text::words(name).next() {
                out.push((w.to_owned(), spec, false));
            }
        } else if !head.starts_with(['{', '(']) {
            if let Some((_, w)) = text::words(head).next() {
                out.push((w.to_owned(), spec, true));
            }
        }
    }
    for id in 0..tree.nodes.len() as NodeId {
        if !matches!(tree.node(id).kind, Kind::Let | Kind::Assign) {
            continue;
        }
        if ancestor(tree, &side.parents, id, &[Kind::Function]).is_some() {
            continue;
        }
        let names: Vec<NodeId> = tree.with_role(id, Role::Target).collect();
        if names.len() != 1 || tree.node(names[0]).kind != Kind::Name {
            continue;
        }
        let Some(value) = tree.child(id, Role::Value) else { continue };
        if tree.node(value).kind != Kind::Call {
            continue;
        }
        let Some(callee) = tree.child(value, Role::Callee) else { continue };
        if tree.node(callee).kind != Kind::Name || tree.name(callee) != "require" {
            continue;
        }
        let Some(arg) = tree.with_role(value, Role::Arg).next() else { continue };
        let slice = side.source.get(tree.node(arg).start as usize..tree.node(arg).end as usize).unwrap_or("");
        if let Some(spec) = unquote(slice) {
            out.push((tree.name(names[0]).to_owned(), spec, false));
        }
    }
    out
}

/// Whether `name` is bound again in this file, or written again by a plain
/// assignment at the start of a statement.
fn js_reassigned(side: &Side, name: &str) -> bool {
    if side.binds.iter().filter(|b| b.name == name).map(|b| b.pos).collect::<HashSet<u32>>().len() > 1 {
        return true;
    }
    for (at, word) in text::words(&side.source) {
        if word != name {
            continue;
        }
        let after = side.source[at + word.len()..].trim_start();
        if !after.starts_with('=') || after.starts_with("==") || after.starts_with("=>") {
            continue;
        }
        let before = side.source[..at].trim_end();
        if before.ends_with("const") || before.ends_with("let") || before.ends_with("var") {
            continue;
        }
        if before.is_empty() || before.ends_with([';', '{', '(', '\n', ',']) {
            return true;
        }
    }
    false
}

/// Whether a Go name is exported: its first letter is a capital.
fn go_exported(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

fn go_os(word: &str) -> bool {
    matches!(word, "aix" | "android" | "darwin" | "dragonfly" | "freebsd" | "hurd" | "illumos" | "ios" | "js" | "linux" | "netbsd" | "openbsd" | "plan9" | "solaris" | "wasiprog" | "windows" | "zos")
}

fn go_arch(word: &str) -> bool {
    matches!(word, "386" | "amd64" | "arm" | "armbe" | "arm64" | "arm64be" | "loong64" | "mips" | "mipsle" | "mips64" | "mips64p32" | "mips64p32le" | "ppc" | "ppc64" | "ppc64le" | "riscv" | "riscv64" | "s390" | "s390x" | "wasm")
}

/// The build a Go file is for, from its file name and its build lines before
/// the package clause, or nothing when every build takes it.
fn go_build(path: &str, source: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let file = path.rsplit('/').next().unwrap_or(path);
    if let Some(stem) = file.strip_suffix(".go") {
        let segs: Vec<&str> = stem.split('_').collect();
        let tail = if segs.last().is_some_and(|l| *l == "test") { &segs[..segs.len().saturating_sub(1)] } else { &segs[..] };
        // The first segment is the name of the file, never a build.
        for seg in tail.iter().skip(1) {
            if go_os(seg) || go_arch(seg) {
                parts.push((*seg).to_owned());
            }
        }
    }
    for line in source.lines() {
        let line = line.trim_start();
        if line.starts_with("package ") {
            break;
        }
        for mark in ["//go:build", "// +build"] {
            if let Some(rest) = line.strip_prefix(mark) {
                let tag: String = rest.chars().filter(|c| !c.is_whitespace()).collect();
                if !tag.is_empty() {
                    parts.push(tag);
                }
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("|"))
}

/// Names a Go file declares at its top: plain functions, types, and the specs
/// of `var` and `const` blocks. A method holds no bare name, so it never counts.
fn go_top(side: &Side) -> BTreeMap<String, u32> {
    let tree = &side.tree;
    let mut out: BTreeMap<String, u32> = BTreeMap::new();
    let mut stack: Vec<NodeId> = tree.children(0).collect();
    while let Some(id) = stack.pop() {
        let node = tree.node(id);
        match node.kind {
            Kind::Function if !node.is(flag::METHOD) && !node.is(flag::LAMBDA) => {
                let name = last_seg(tree.name(id));
                if !name.is_empty() && name != "_" {
                    out.entry(name).or_insert_with(|| side.line(node.start));
                }
            }
            Kind::Class => {
                let name = last_seg(tree.name(id));
                if !name.is_empty() && name != "_" {
                    out.entry(name).or_insert_with(|| side.line(node.start));
                }
            }
            Kind::Let => {
                let mut names = Vec::new();
                for target in tree.with_role(id, Role::Target) {
                    targets(tree, target, &mut names);
                }
                for at in names {
                    let name = tree.name(at);
                    if !name.is_empty() && name != "_" {
                        out.entry(name.to_owned()).or_insert_with(|| side.line(tree.node(at).start));
                    }
                }
            }
            Kind::Block => stack.extend(tree.children(id)),
            _ => {}
        }
    }
    out
}

/// Whether the two sides are tagged in a way that may still agree: tagged
/// differently, or tagged at all while another tagged file of the folder
/// declared the name at the base.
fn go_tagged(here: &Option<String>, there: &Option<String>, other: bool) -> bool {
    match (here, there) {
        (Some(a), Some(b)) if a != b => true,
        _ => (here.is_some() || there.is_some()) && other,
    }
}

struct GoBase {
    path: String,
    text: String,
    side: Option<Side>,
}

/// The files of a folder at the base, with what each declared there.
fn go_folder_base(root: &Path, base: &str, dir: &str, names: &HashSet<String>, changed: &[String]) -> Vec<GoBase> {
    let mut paths: BTreeSet<String> = names.iter().filter(|p| p.ends_with(".go") && folder(p.as_str()) == dir).cloned().collect();
    for p in changed {
        if p.ends_with(".go") && folder(p) == dir {
            paths.insert(p.clone());
        }
    }
    let mut out = Vec::new();
    for path in paths {
        if let Some(bytes) = files::at(root, base, &path).ok().flatten() {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let side = side(&path, &text);
            out.push(GoBase { path, text, side });
        }
    }
    out
}

/// Whether another tagged file of the folder declared `name` at the base, in
/// `pkg`. A tagged file not read there counts as declaring it.
fn go_other_declared(files: &[GoBase], skip: &str, pkg: &str, name: &str) -> bool {
    files.iter().any(|f| {
        if f.path == skip || go_build(&f.path, &f.text).is_none() {
            return false;
        }
        match &f.side {
            Some(s) if s.broken => true,
            Some(s) => s.package.as_str() == pkg && go_top(s).contains_key(name),
            None => true,
        }
    })
}

struct GoFolder {
    blind: bool,
    sides: BTreeMap<String, Side>,
}

/// The Go files of a folder as they stand, or blind when one is not read whole.
fn go_folder_now(root: &Path, names: &HashSet<String>, dir: &str) -> GoFolder {
    let mut blind = false;
    let mut sides: BTreeMap<String, Side> = BTreeMap::new();
    let mut paths: Vec<&String> = names.iter().filter(|p| p.ends_with(".go") && folder(p.as_str()) == dir).collect();
    paths.sort();
    for path in paths {
        if let Some(s) = files::text(&root.join(path)).ok().and_then(|t| side(path, &t)) {
            if s.broken {
                blind = true;
            } else {
                sides.insert(path.clone(), s);
            }
        } else {
            blind = true;
        }
    }
    GoFolder { blind, sides }
}

/// The import path, by segments, that names `dir` when a `go.mod` at it or
/// over it says the module.
fn go_target_segs(root: &Path, names: &HashSet<String>, dir: &str) -> Option<Vec<String>> {
    let mut anc = dir.to_owned();
    loop {
        let gm = if anc.is_empty() { "go.mod".to_owned() } else { format!("{anc}/go.mod") };
        if names.contains(&gm) {
            let text = files::text(&root.join(&gm)).ok()?;
            for line in text.lines() {
                let Some(rest) = line.trim_start().strip_prefix("module") else { continue };
                if rest.starts_with(text::is_word) {
                    continue;
                }
                let module: String = rest.trim_start().chars().take_while(|c| !c.is_whitespace()).collect();
                if module.is_empty() {
                    continue;
                }
                let mut segs: Vec<String> = module.split('/').filter(|s| !s.is_empty()).map(|s| (*s).to_owned()).collect();
                let over = anc.split('/').filter(|s| !s.is_empty()).count();
                segs.extend(dir.split('/').filter(|s| !s.is_empty()).skip(over).map(|s| (*s).to_owned()));
                return Some(segs);
            }
            return None;
        }
        if anc.is_empty() {
            return None;
        }
        anc = anc.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_owned());
    }
}

struct GoImport {
    alias: Option<String>,
    path: String,
}

/// Imports of a Go file as written: the alias when there is one, the path dotted.
fn go_imports(side: &Side) -> Vec<GoImport> {
    let tree = &side.tree;
    let mut out = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::Import {
            continue;
        }
        let mut alias = None;
        for child in tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName) {
            alias = Some(match tree.child(child, Role::Target) {
                Some(t) => tree.name(t).to_owned(),
                None => "*".to_owned(),
            });
            break;
        }
        out.push(GoImport { alias, path: tree.name(id).to_owned() });
    }
    out
}

/// Names bound in each function or type of a Go file: parameters, named
/// results, `:=` and `var` targets, range targets, labels, types written
/// inside a function, and type parameters.
fn go_bound(side: &Side) -> HashMap<NodeId, HashSet<String>> {
    let tree = &side.tree;
    let mut out: HashMap<NodeId, HashSet<String>> = HashMap::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if !matches!(node.kind, Kind::Function | Kind::Class) {
            continue;
        }
        let mut set: HashSet<String> = HashSet::new();
        for child in tree.children(id) {
            let part = tree.node(child);
            if matches!(part.role, Role::Param | Role::TypeParam) {
                let word = tree.name(child);
                if !word.is_empty() && word != "_" {
                    set.insert(word.to_owned());
                }
            }
        }
        if node.kind == Kind::Function {
            let mut stack: Vec<NodeId> = tree.children(id).collect();
            while let Some(n) = stack.pop() {
                match tree.node(n).kind {
                    Kind::Function => {}
                    Kind::Class => {
                        let word = last_seg(tree.name(n));
                        if !word.is_empty() && word != "_" {
                            set.insert(word);
                        }
                    }
                    Kind::Let | Kind::Loop => {
                        for target in tree.with_role(n, Role::Target) {
                            let mut names = Vec::new();
                            targets(tree, target, &mut names);
                            for at in names {
                                let word = tree.name(at);
                                if !word.is_empty() && word != "_" {
                                    set.insert(word.to_owned());
                                }
                            }
                        }
                        stack.extend(tree.children(n));
                    }
                    Kind::Label => {
                        let word = tree.name(n);
                        if !word.is_empty() && word != "_" {
                            set.insert(word.to_owned());
                        }
                        stack.extend(tree.children(n));
                    }
                    _ => stack.extend(tree.children(n)),
                }
            }
        }
        out.insert(id, set);
    }
    out
}

/// Whether a binding of a function or type around `use_id` covers `name`.
fn go_bound_at(side: &Side, sets: &HashMap<NodeId, HashSet<String>>, name: &str, use_id: NodeId) -> bool {
    let mut cur = use_id;
    while let Some(&p) = side.parents.get(cur as usize) {
        if p == u32::MAX {
            return false;
        }
        if sets.get(&p).is_some_and(|s| s.contains(name)) {
            return true;
        }
        cur = p;
    }
    false
}

/// Bare uses of `name` in a Go file, with their nodes: a written name or type,
/// never a binding target, a composite key, or a word after a dot.
fn go_bare(side: &Side, name: &str) -> Vec<(u32, NodeId)> {
    let tree = &side.tree;
    let mut out = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        match node.kind {
            Kind::Name => {
                if tree.name(id) != name || node.role == Role::Key {
                    continue;
                }
                if node.role == Role::Target {
                    // Only a plain assignment writes a package name; `:=` binds it.
                    let parent = side.parents.get(id as usize).copied().unwrap_or(u32::MAX);
                    if parent == u32::MAX || tree.node(parent).kind != Kind::Assign {
                        continue;
                    }
                }
                if above(tree, &side.parents, id, |k| k == Kind::Import, |_| false) {
                    continue;
                }
                out.push((side.line(node.start), id));
            }
            Kind::Type if node.role != Role::TypeParam => {
                if above(tree, &side.parents, id, |k| k == Kind::Import, |_| false) {
                    continue;
                }
                let written = tree.name(id);
                for (at, word) in text::words(written) {
                    if word != name || written[..at].trim_end().ends_with('.') {
                        continue;
                    }
                    out.push((side.line(node.start + at as u32), id));
                }
            }
            _ => {}
        }
    }
    out
}

/// Uses of `qual.name` in a Go file: a selector, or a qualified type as written.
fn go_qualified(side: &Side, qual: &str, name: &str) -> Vec<(u32, NodeId)> {
    let tree = &side.tree;
    let mut out = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind == Kind::Member && tree.name(id) == name {
            if let Some(obj) = tree.child(id, Role::Object) {
                if tree.node(obj).kind == Kind::Name && tree.name(obj) == qual {
                    out.push((side.line(node.start), id));
                }
            }
        }
        if node.kind == Kind::Type && node.role != Role::TypeParam {
            let written = tree.name(id);
            let words: Vec<(usize, &str)> = text::words(written).collect();
            for pair in words.windows(2) {
                if pair[0].1 == qual && pair[1].1 == name && written[pair[0].0 + pair[0].1.len()..pair[1].0].trim() == "." {
                    out.push((side.line(node.start + pair[0].0 as u32), id));
                }
            }
        }
    }
    out
}

/// `declared in target:line`, with where it is now when exactly one file declares it.
fn go_was(target: &str, line: u32, places: &[(String, u32)]) -> String {
    let was = format!("declared in {target}:{line}");
    let paths: BTreeSet<&str> = places.iter().map(|(p, _)| p.as_str()).collect();
    if paths.len() != 1 {
        return was;
    }
    let path = paths.iter().next().expect("one above");
    let now_line = places.iter().filter(|(p, _)| p.as_str() == *path).map(|(_, l)| *l).min().unwrap_or(1);
    format!("{was}; now in {path}:{now_line}")
}

/// The words before `name` in the text of a declaration at `start`.
fn sk_head(source: &str, start: u32, name: &str) -> String {
    let slice = source.get(start as usize..).unwrap_or("");
    for (at, word) in text::words(slice) {
        if word == name {
            return slice[..at].to_owned();
        }
    }
    String::new()
}

/// Whether a declaration is seen only in its file, or is `expect` or `actual`.
fn sk_hidden(side: &Side, id: NodeId, name: &str) -> bool {
    let node = side.tree.node(id);
    let head = sk_head(&side.source, node.start, name);
    let clean = head.replace("private(set)", " ");
    let words: Vec<&str> = text::words(&clean).map(|(_, w)| w).collect();
    (node.is(flag::PRIVATE) && !head.contains("private(set)"))
        || words.iter().any(|w| matches!(*w, "private" | "fileprivate"))
        || side.lang == Lang::Kotlin && words.iter().any(|w| matches!(*w, "expect" | "actual"))
}

/// The line where `name` stands in the declaration at `id`.
fn sk_name_line(side: &Side, id: NodeId, name: &str) -> u32 {
    let node = side.tree.node(id);
    let slice = side.source.get(node.start as usize..node.end as usize).unwrap_or("");
    for (at, word) in text::words(slice) {
        if word == name {
            return side.line(node.start + at as u32);
        }
    }
    side.line(node.start)
}

fn sk_put(out: &mut BTreeMap<String, u32>, name: &str, line: u32) {
    if !name.is_empty() && name != "_" {
        let held = out.entry(name.to_owned()).or_insert(line);
        if line < *held {
            *held = line;
        }
    }
}

/// Names a Swift or Kotlin file declares at its top: functions, types and
/// values, through a package, a `#if` and what only groups statements.
/// An extension declares no top name, and a receiver parameter in Kotlin
/// makes a function a member of its receiver, not a top name.
fn sk_top(side: &Side) -> BTreeMap<String, u32> {
    let tree = &side.tree;
    let mut out: BTreeMap<String, u32> = BTreeMap::new();
    let mut stack: Vec<NodeId> = tree.children(0).collect();
    while let Some(id) = stack.pop() {
        let node = tree.node(id);
        match node.kind {
            Kind::Function if !node.is(flag::METHOD) && !node.is(flag::LAMBDA) => {
                if side.lang == Lang::Kotlin && tree.children(id).any(|c| tree.node(c).kind == Kind::Param && tree.name(c) == "this") {
                    continue;
                }
                let name = last_seg(&member_word(side.lang, tree.name(id)));
                if !name.is_empty() && !sk_hidden(side, id, &name) {
                    let line = sk_name_line(side, id, &name);
                    sk_put(&mut out, &name, line);
                }
            }
            Kind::Class if node.op == Op::Namespace => stack.extend(tree.children(id)),
            Kind::Class if node.op != Op::Impl => {
                let name = last_seg(tree.name(id));
                if !name.is_empty() && !sk_hidden(side, id, &name) {
                    let line = sk_name_line(side, id, &name);
                    sk_put(&mut out, &name, line);
                }
            }
            Kind::Let => {
                let mut names = Vec::new();
                for target in tree.with_role(id, Role::Target) {
                    targets(tree, target, &mut names);
                }
                for at in names {
                    let raw = tree.name(at);
                    if raw.contains('.') {
                        continue;
                    }
                    let name = bare(side.lang, raw);
                    if !name.is_empty() && !sk_hidden(side, id, name) {
                        sk_put(&mut out, name, side.line(tree.node(at).start));
                    }
                }
            }
            Kind::Block | Kind::If | Kind::Try | Kind::Catch | Kind::With => stack.extend(tree.children(id)),
            _ => {}
        }
    }
    out
}

/// Whether `id` stands in a function: a name bound there holds only there.
fn sk_in_function(side: &Side, mut id: NodeId) -> bool {
    while let Some(&parent) = side.parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        if side.tree.node(parent).kind == Kind::Function {
            return true;
        }
        id = parent;
    }
    false
}

/// Every name a Swift or Kotlin file declares outside a function, at any
/// depth and of any kind. A parameter or local binds only in its function;
/// `sk_bound_at` reads those at each use.
fn sk_any_names(side: &Side) -> HashSet<String> {
    let tree = &side.tree;
    let mut out: HashSet<String> = HashSet::new();
    let mut add = |word: &str| {
        let word = bare(side.lang, word);
        if !word.is_empty() && word != "_" {
            out.insert(word.to_owned());
        }
    };
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        match node.kind {
            Kind::Function if !sk_in_function(side, id) => add(&last_seg(&member_word(side.lang, tree.name(id)))),
            Kind::Class if node.op != Op::Impl && node.op != Op::Namespace => add(&last_seg(tree.name(id))),
            Kind::Let if !sk_in_function(side, id) => {
                let mut names = Vec::new();
                for target in tree.with_role(id, Role::Target) {
                    targets(tree, target, &mut names);
                }
                for at in names {
                    add(tree.name(at));
                }
            }
            Kind::Type if node.role == Role::TypeParam => add(tree.name(id)),
            _ => {}
        }
    }
    for decl in &side.facts.decls {
        if decl.parent == read::NONE || decl.member {
            add(&decl.name);
            for case in decl.cases.iter().chain(&decl.also) {
                add(case);
            }
        }
    }
    out
}

/// Names bound in each function or type of a Swift or Kotlin file.
fn sk_bound(side: &Side) -> HashMap<NodeId, HashSet<String>> {
    let tree = &side.tree;
    let mut out: HashMap<NodeId, HashSet<String>> = HashMap::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if !matches!(node.kind, Kind::Function | Kind::Class) {
            continue;
        }
        let mut set: HashSet<String> = HashSet::new();
        for child in tree.children(id) {
            let part = tree.node(child);
            if matches!(part.role, Role::Param | Role::TypeParam) {
                let word = last_seg(tree.name(child));
                if !word.is_empty() && word != "_" {
                    set.insert(word);
                }
            }
        }
        if node.kind == Kind::Function {
            let mut stack: Vec<NodeId> = tree.children(id).collect();
            while let Some(n) = stack.pop() {
                match tree.node(n).kind {
                    Kind::Function => {
                        let word = last_seg(tree.name(n));
                        if !word.is_empty() && word != "_" && !tree.node(n).is(flag::LAMBDA) {
                            set.insert(word);
                        }
                    }
                    Kind::Class => {
                        let word = last_seg(tree.name(n));
                        if !word.is_empty() && word != "_" {
                            set.insert(word);
                        }
                    }
                    Kind::Let | Kind::Loop | Kind::Catch | Kind::Item | Kind::Clause => {
                        for target in tree.with_role(n, Role::Target) {
                            let mut names = Vec::new();
                            targets(tree, target, &mut names);
                            for at in names {
                                let word = tree.name(at);
                                if !word.is_empty() && word != "_" {
                                    set.insert(word.to_owned());
                                }
                            }
                        }
                        stack.extend(tree.children(n));
                    }
                    Kind::Case => {
                        for pattern in tree.with_role(n, Role::Pattern) {
                            let mut names = Vec::new();
                            targets(tree, pattern, &mut names);
                            for at in names {
                                let word = tree.name(at);
                                if word.starts_with(|c: char| c.is_lowercase() || c == '_') {
                                    set.insert(word.to_owned());
                                }
                            }
                        }
                        stack.extend(tree.children(n));
                    }
                    _ => stack.extend(tree.children(n)),
                }
            }
        }
        out.insert(id, set);
    }
    out
}

/// Whether a binding of a function or type around `use_id` covers `name`.
fn sk_bound_at(side: &Side, sets: &HashMap<NodeId, HashSet<String>>, name: &str, use_id: NodeId) -> bool {
    let mut cur = use_id;
    while let Some(&parent) = side.parents.get(cur as usize) {
        if parent == u32::MAX {
            return false;
        }
        if sets.get(&parent).is_some_and(|s| s.contains(name)) {
            return true;
        }
        cur = parent;
    }
    false
}

/// Whether `id` stands in a `#if` branch.
fn sk_in_preproc(side: &Side, mut id: NodeId) -> bool {
    while let Some(&parent) = side.parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = side.tree.node(parent);
        if node.kind == Kind::If && node.op == Op::Preproc {
            return true;
        }
        id = parent;
    }
    false
}

/// The module of a Swift file: the target folder of its `Package.swift`, else
/// the folder holding its Xcode project with all below it. Without either
/// marker in the project, the whole project is one module.
fn swift_module(path: &str, names: &HashSet<String>) -> Option<String> {
    let segs: Vec<&str> = path.split('/').collect();
    for i in 0..segs.len() {
        if (segs[i] == "Sources" || segs[i] == "Tests") && i + 2 < segs.len() {
            let pkg = segs[..i].join("/");
            let file = if pkg.is_empty() { "Package.swift".to_owned() } else { format!("{pkg}/Package.swift") };
            if names.contains(&file) {
                return Some(segs[..i + 2].join("/"));
            }
        }
    }
    let mut roots: Vec<String> = Vec::new();
    for name in names {
        let parts: Vec<&str> = name.split('/').collect();
        for (i, seg) in parts.iter().enumerate() {
            if seg.ends_with(".xcodeproj") {
                let root = parts[..i].join("/");
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
    }
    let mut best: Option<String> = None;
    for root in &roots {
        if root.is_empty() || path == root.as_str() || path.starts_with(&format!("{root}/")) {
            if best.as_ref().is_none_or(|held| root.len() > held.len()) {
                best = Some(root.clone());
            }
        }
    }
    if let Some(root) = best {
        return Some(root);
    }
    let marked = names.iter().any(|n| n == "Package.swift" || n.ends_with("/Package.swift") || n.split('/').any(|s| s.ends_with(".xcodeproj")));
    if marked { None } else { Some(String::new()) }
}

/// Whether a Swift file sees the names of `from_module`: its own module, an
/// import of that module, or an import of a module that re-exports it with
/// `@_exported import`, the pairs in `reexported` as `(re-exporter, exported)`.
fn swift_sees(using: &Side, using_module: &str, from_module: &str, reexported: &HashSet<(String, String)>) -> bool {
    if using_module == from_module {
        return true;
    }
    let target = from_module.rsplit('/').next().unwrap_or("");
    if target.is_empty() {
        return false;
    }
    let mut heard: HashSet<&str> = using.imports.iter().map(|r| r.module.as_str()).collect();
    if heard.contains(target) {
        return true;
    }
    loop {
        let fresh: Vec<&str> = reexported.iter().filter(|(from, to)| heard.contains(from.as_str()) && !heard.contains(to.as_str())).map(|(_, to)| to.as_str()).collect();
        if fresh.is_empty() {
            return false;
        }
        for got in fresh {
            if got == target {
                return true;
            }
            heard.insert(got);
        }
    }
}

/// Members written in a type or an extension: their type, their name, the line
/// of the name. With `static_only`, only static ones seen outside their file.
fn sk_members_of(side: &Side, static_only: bool) -> Vec<(String, String, u32)> {
    let tree = &side.tree;
    let mut out: Vec<(String, String, u32)> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let here = tree.node(id);
        if here.kind != Kind::Class || here.op == Op::Namespace {
            continue;
        }
        let ty = last_seg(tree.name(id));
        if ty.is_empty() {
            continue;
        }
        let mut parts: Vec<NodeId> = Vec::new();
        for child in tree.children(id) {
            let node = tree.node(child);
            if node.kind == Kind::Block && node.role == Role::Body {
                parts.extend(tree.children(child));
            } else {
                parts.push(child);
            }
        }
        for child in parts {
            let node = tree.node(child);
            match node.kind {
                Kind::Function => {
                    if static_only && !node.is(flag::STATIC) {
                        continue;
                    }
                    let name = last_seg(&member_word(side.lang, tree.name(child)));
                    if !name.is_empty() && name != "_" && !(static_only && sk_hidden(side, child, &name)) {
                        let line = sk_name_line(side, child, &name);
                        out.push((ty.clone(), name, line));
                    }
                }
                Kind::Let => {
                    if static_only && !node.is(flag::STATIC) {
                        continue;
                    }
                    let mut names = Vec::new();
                    for target in tree.with_role(child, Role::Target) {
                        targets(tree, target, &mut names);
                    }
                    for at in names {
                        let raw = tree.name(at);
                        if raw.contains('.') {
                            continue;
                        }
                        let name = bare(side.lang, raw).to_owned();
                        if !name.is_empty() && name != "_" && !(static_only && sk_hidden(side, child, &name)) {
                            out.push((ty.clone(), name, side.line(tree.node(at).start)));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Uses written `ty.member` in a file, with their nodes.
fn sk_member_uses(side: &Side, ty: &str, member: &str) -> Vec<(u32, NodeId)> {
    let tree = &side.tree;
    let mut out = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind != Kind::Member || matches!(node.role, Role::Target | Role::Type) {
            continue;
        }
        if member_word(side.lang, tree.name(id)) != member {
            continue;
        }
        if above(tree, &side.parents, id, |k| matches!(k, Kind::Import | Kind::ScopeDecl | Kind::Label), |r| matches!(r, Role::Target | Role::Pattern)) {
            continue;
        }
        let Some(object) = tree.child(id, Role::Object) else { continue };
        if type_segment(tree, object).as_deref() != Some(ty) {
            continue;
        }
        out.push((side.line(node.start), id));
    }
    out
}

/// One changed file, as it was and as it is, for the helpers below.
struct SidePair<'a> {
    path: &'a str,
    old: Option<&'a Side>,
    now: Option<&'a Side>,
}

/// Files at `base`, by path: where an import pointed then, though the file is gone now.
fn base_names(root: &Path, base: &str) -> HashSet<String> {
    let Some(out) = files::git(root, &["ls-tree", "-r", "-z", "--name-only", base]) else { return HashSet::new() };
    out.split(|b| *b == 0).filter(|n| !n.is_empty()).map(|n| String::from_utf8_lossy(n).into_owned()).collect()
}

/// The namespace a PHP `use` of `target` names, dotted: `App\Util` is `App.Util`.
fn php_parent(module: &str) -> String {
    module.replace('\\', ".").trim_start_matches('.').trim_end_matches('.').to_owned()
}

/// Whether a PHP import of `module` points at `target`, by the namespace `target` declares in `sides`.
fn php_target(module: &str, target: &str, sides: &HashMap<&str, &Side>) -> Option<String> {
    let side = sides.get(target).copied()?;
    (side.lang == Lang::Php && side.namespace == php_parent(module)).then(|| target.to_owned())
}

/// The file an import that asked for a gone name points at: the one it resolves to now, or, when it
/// resolves nowhere now, the one it resolved to at the base. One it now resolves to elsewhere says nothing.
fn import_target(importer: &str, module: &str, family: Lang, target: &str, names: &HashSet<String>, at_base: &HashSet<String>, now_sides: &HashMap<&str, &Side>, old_sides: &HashMap<&str, &Side>) -> Option<String> {
    let now = match family {
        Lang::Python => python_file(importer, module, names),
        Lang::TypeScript => script_file(importer, module, names),
        Lang::Rust => rust_file(importer, module, names),
        Lang::Java => jvm_file(module, names),
        Lang::Php => php_target(module, target, now_sides),
        _ => None,
    };
    if now.is_some() {
        return now;
    }
    match family {
        Lang::Python => python_file(importer, module, at_base),
        Lang::TypeScript => script_file(importer, module, at_base),
        Lang::Rust => rust_file(importer, module, at_base),
        Lang::Java => jvm_file(module, at_base),
        Lang::Php => php_target(module, target, old_sides),
        _ => None,
    }
}

/// How many `namespace` lines a PHP text holds: past one, whose names are whose is not read off it.
fn php_namespaces(source: &str) -> usize {
    source.lines().filter(|l| { let t = l.trim_start(); t.starts_with("namespace") && !t["namespace".len()..].starts_with(text::is_word) }).count()
}

/// The word just before `at`, or nothing: `new` of `new Tag`, `instanceof` of `$t instanceof Tag`.
fn before_word(source: &str, at: u32) -> String {
    let upto = source.get(..(at as usize).min(source.len())).unwrap_or("").trim_end();
    let mut start = upto.len();
    while start > 0 && matches!(upto.as_bytes()[start - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_') {
        start -= 1;
    }
    while !upto.is_char_boundary(start) {
        start += 1;
    }
    upto[start..].to_owned()
}

/// Whether `id` stands for a class in PHP: a type, the object of a static access, a made one, a base,
/// an attribute, or what follows `instanceof`. A `$variable` never does.
fn php_class_use(side: &Side, id: NodeId) -> bool {
    let tree = &side.tree;
    let node = tree.node(id);
    if node.kind == Kind::Name && tree.name(id).starts_with('$') {
        return false;
    }
    if node.kind == Kind::Type || matches!(node.role, Role::Type | Role::Decorator | Role::Base) {
        return true;
    }
    if before_word(&side.source, node.start) == "instanceof" {
        return true;
    }
    let Some(&parent) = side.parents.get(id as usize) else { return false };
    if parent == u32::MAX {
        return false;
    }
    let up = tree.node(parent);
    match up.kind {
        Kind::Member => node.role == Role::Object,
        Kind::Call => node.role == Role::Callee && before_word(&side.source, node.start) == "new",
        _ => {
            let mut cur = id;
            while let Some(&p) = side.parents.get(cur as usize) {
                if p == u32::MAX || matches!(tree.node(p).kind, Kind::Class | Kind::Function) {
                    break;
                }
                if tree.node(p).role == Role::Decorator {
                    return true;
                }
                cur = p;
            }
            false
        }
    }
}

/// A name as written at `id`, in the text under it: a qualified name is held as members, each named by its last part.
fn php_written(side: &Side, id: NodeId) -> String {
    let node = side.tree.node(id);
    let written = side.source.get(node.start as usize..node.end as usize).unwrap_or("").trim();
    if !written.is_empty() {
        return written.to_owned();
    }
    side.tree.name(id).to_owned()
}

/// A written PHP name resolved in `ns`, dotted: a leading `\` or no space names it in full, else it stands under `ns`.
fn php_resolved(written: &str, ns: &str) -> Option<String> {
    let fqcn = php_fqcn(written)?;
    if written.trim().starts_with('\\') || ns.is_empty() {
        Some(fqcn)
    } else {
        Some(format!("{}\\{}", ns.replace('.', "\\"), fqcn))
    }
}

/// A written name as a full PHP name: `\App\Tag` is `App\Tag`, and `Tag` alone is `Tag`.
fn php_fqcn(written: &str) -> Option<String> {
    let written = written.trim().trim_start_matches('\\');
    let segs: Vec<&str> = written.split('\\').collect();
    if segs.iter().any(|s| s.is_empty() || !s.chars().all(|c| c.is_alphanumeric() || c == '_')) {
        return None;
    }
    Some(segs.join("\\"))
}

/// Whether `id` stands in a class that takes traits, or in a function: a `use` there imports no file name.
fn in_class_or_function(side: &Side, mut id: NodeId) -> bool {
    while let Some(&parent) = side.parents.get(id as usize) {
        if parent == u32::MAX {
            return false;
        }
        let node = side.tree.node(parent);
        if node.kind == Kind::Function || node.kind == Kind::Class && node.op != Op::Namespace {
            return true;
        }
        id = parent;
    }
    false
}

/// Class names a PHP file imports at its top: their local name, the name imported, and the space it is from.
/// A `use function` or `use const` imports no class, and a trait `use` imports none either.
fn php_class_imports(side: &Side) -> Vec<(String, String, String)> {
    let tree = &side.tree;
    let mut out = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        if tree.node(id).kind != Kind::Import || in_class_or_function(side, id) {
            continue;
        }
        let module = tree.name(id).to_owned();
        let mut any = false;
        for child in tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName) {
            any = true;
            let upto = side.source.get(..tree.node(child).start as usize).unwrap_or("");
            let from = upto.rfind(|c| matches!(c, ';' | '{' | '}' | ',')).map_or(0, |i| i + 1);
            let segment = upto.get(from..).unwrap_or("");
            let at = side.source.get(tree.node(child).start as usize..).unwrap_or("");
            if text::words(segment).any(|(_, w)| w == "function" || w == "const") || text::words(at).next().is_some_and(|(_, w)| w == "function" || w == "const") {
                continue;
            }
            let mut original = tree.name(child).to_owned();
            if original.is_empty() {
                original = module.clone();
            }
            if original.is_empty() || original == "*" {
                continue;
            }
            let local = tree.child(child, Role::Target).map_or_else(|| original.clone(), |t| tree.name(t).to_owned());
            out.push((local, original, module.clone()));
        }
        // A global `use Tag;` holds no named part: the module is the name.
        if !any && !module.is_empty() {
            let upto = side.source.get(..tree.node(id).start as usize).unwrap_or("");
            let from = upto.rfind(|c| matches!(c, ';' | '{' | '}' | ',')).map_or(0, |i| i + 1);
            let segment = upto.get(from..).unwrap_or("");
            let slice = side.source.get(tree.node(id).start as usize..tree.node(id).end as usize).unwrap_or("");
            if !text::words(segment).any(|(_, w)| w == "function" || w == "const") && !text::words(slice).any(|(_, w)| w == "function" || w == "const") {
                out.push((module.clone(), module.clone(), module.clone()));
            }
        }
    }
    out
}

/// Types of PHP a change took, or lost the file of, still written in full or bare in their own space.
/// A file that imports the type is told at its import, as for every other language; this is for the rest.
fn php_type_uses(root: &Path, names: &[String], pairs: &[SidePair]) -> Vec<Lost> {
    struct Cand {
        fqcn: String,
        short: String,
        ns: String,
        from: String,
        line: u32,
    }
    let mut cands: Vec<Cand> = Vec::new();
    for pair in pairs {
        let Some(old) = pair.old else { continue };
        if old.lang != Lang::Php || old.broken || files::vendored(pair.path) || files::generated(&old.source) || php_namespaces(&old.source) > 1 {
            continue;
        }
        if pair.now.is_some_and(|n| n.broken || files::generated(&n.source)) {
            continue;
        }
        for decl in &old.facts.decls {
            if decl.parent != read::NONE || !matches!(decl.kind, "class" | "type") {
                continue;
            }
            let short = bare(old.lang, &decl.name).to_owned();
            if short.is_empty() || short == "_" {
                continue;
            }
            let fqcn = if old.namespace.is_empty() { short.clone() } else { format!("{}\\{}", old.namespace.replace('.', "\\"), short) };
            let still_there = pair.now.is_some_and(|n| {
                n.namespace == old.namespace
                    && n.facts.decls.iter().any(|d| d.parent == read::NONE && matches!(d.kind, "class" | "type") && bare(n.lang, &d.name) == short)
            });
            if still_there || cands.iter().any(|c| c.fqcn == fqcn && c.from == pair.path) {
                continue;
            }
            cands.push(Cand { fqcn, short, ns: old.namespace.clone(), from: pair.path.to_owned(), line: decl.line });
        }
    }
    if cands.is_empty() {
        return Vec::new();
    }
    let shorts: HashSet<&str> = cands.iter().map(|c| c.short.as_str()).collect();
    let mut blocked: HashSet<String> = HashSet::new();
    let mut declared: HashSet<String> = HashSet::new();
    let mut scanned: Vec<Side> = Vec::new();
    for path in names {
        if path.rsplit('.').next() != Some("php") || files::vendored(path) {
            continue;
        }
        let Ok(source) = files::text(&root.join(path)) else { continue };
        let mentioned: Vec<String> = text::words(&source).map(|(_, w)| w).filter(|w| shorts.contains(w)).map(str::to_owned).collect();
        if mentioned.is_empty() {
            continue;
        }
        match side(path, &source) {
            Some(s) if !s.broken && s.lang == Lang::Php && !files::generated(&s.source) => {
                if php_namespaces(&s.source) > 1 {
                    blocked.extend(mentioned);
                    continue;
                }
                for decl in &s.facts.decls {
                    if decl.parent == read::NONE && matches!(decl.kind, "class" | "type") {
                        let name = bare(s.lang, &decl.name);
                        if !name.is_empty() {
                            declared.insert(if s.namespace.is_empty() { name.to_owned() } else { format!("{}\\{}", s.namespace.replace('.', "\\"), name) });
                        }
                    }
                }
                scanned.push(s);
            }
            _ => blocked.extend(mentioned),
        }
    }
    let mut out = Vec::new();
    for cand in &cands {
        if blocked.contains(&cand.short) || declared.contains(&cand.fqcn) {
            continue;
        }
        for using in &scanned {
            let imported = using.imports.iter().any(|r| {
                if r.local != cand.short {
                    return false;
                }
                let parent = php_parent(&r.module);
                let fqcn = if parent.is_empty() { r.original.clone() } else { format!("{}\\{}", parent.replace('.', "\\"), r.original) };
                fqcn == cand.fqcn
            });
            if imported {
                continue;
            }
            let bound_elsewhere = using.imports.iter().any(|r| r.local == cand.short);
            // A trait taken in a class: `use Tag;` inside it, written bare or in full.
            for id in 0..using.tree.nodes.len() as NodeId {
                if using.tree.node(id).kind != Kind::Import || !in_class_or_function(using, id) {
                    continue;
                }
                let module = using.tree.name(id).to_owned();
                let mut any = false;
                for child in using.tree.children(id).filter(|c| using.tree.node(*c).kind == Kind::ImportName) {
                    any = true;
                    let original = using.tree.name(child).to_owned();
                    let slice = php_written(using, child);
                    let first = slice.split(" as ").next().unwrap_or("").trim();
                    let written = if first.starts_with('\\') { first.to_owned() } else if original.is_empty() { module.replace('.', "\\") } else if module.is_empty() { original.clone() } else { format!("{}\\{}", module.replace('.', "\\"), original) };
                    if php_resolved(&written, &using.namespace).as_deref() == Some(cand.fqcn.as_str()) {
                        out.push(Lost { path: using.path.clone(), line: using.line(using.tree.node(child).start), name: cand.short.clone(), was: format!("declared in {}:{}", cand.from, cand.line), declared_file: Some(cand.from.clone()), declared_line: Some(cand.line) });
                    }
                }
                let alone = php_written(using, id);
                let alone = alone.split(" as ").next().unwrap_or("").trim();
                let alone = if alone.starts_with('\\') { alone.to_owned() } else { module.replace('.', "\\") };
                if !any && php_resolved(&alone, &using.namespace).as_deref() == Some(cand.fqcn.as_str()) {
                    out.push(Lost { path: using.path.clone(), line: using.line(using.tree.node(id).start), name: cand.short.clone(), was: format!("declared in {}:{}", cand.from, cand.line), declared_file: Some(cand.from.clone()), declared_line: Some(cand.line) });
                }
            }
            for id in 0..using.tree.nodes.len() as NodeId {
                let node = using.tree.node(id);
                if !matches!(node.kind, Kind::Name | Kind::Type | Kind::Member) || matches!(node.role, Role::Target | Role::Pattern | Role::Key | Role::TypeParam) {
                    continue;
                }
                if above(&using.tree, &using.parents, id, |k| k == Kind::Import, |_| false) || !php_class_use(using, id) {
                    continue;
                }
                let written = php_written(using, id);
                // An inner part of a longer written name is that name, not this one.
                let inner = using.parents.get(id as usize).copied().filter(|p| *p != u32::MAX && using.tree.node(*p).kind == Kind::Member).is_some_and(|p| {
                    let parent = php_written(using, p);
                    let parent = parent.trim_start_matches('\\');
                    let inner = written.trim_start_matches('\\');
                    parent.starts_with(inner) && parent[inner.len()..].starts_with('\\')
                });
                if inner {
                    continue;
                }
                let full = written.contains('\\') && php_resolved(&written, &using.namespace).as_deref() == Some(cand.fqcn.as_str());
                let bare_same = written == cand.short && !bound_elsewhere && using.namespace == cand.ns;
                if full || bare_same {
                    out.push(Lost { path: using.path.clone(), line: using.line(node.start), name: cand.short.clone(), was: format!("declared in {}:{}", cand.from, cand.line), declared_file: Some(cand.from.clone()), declared_line: Some(cand.line) });
                }
            }
        }
    }
    out
}

/// A PHP `use` line a change took, while the file still writes the short name as a class.
/// Nothing is said when a class of that name stands in the file's own space, or another `use` gives it.
fn php_use_gone(root: &Path, names: &[String], pairs: &[SidePair]) -> Vec<Lost> {
    struct Cand {
        path: String,
        local: String,
        ns: String,
    }
    let mut cands: Vec<Cand> = Vec::new();
    for pair in pairs {
        let (Some(old), Some(now)) = (pair.old, pair.now) else { continue };
        if old.lang != Lang::Php || now.lang != Lang::Php || old.broken || now.broken || files::vendored(pair.path) || files::generated(&old.source) || files::generated(&now.source) {
            continue;
        }
        if php_namespaces(&old.source) > 1 || php_namespaces(&now.source) > 1 {
            continue;
        }
        let given: HashSet<String> = php_class_imports(now).into_iter().map(|(local, _, _)| local).collect();
        for (local, _, _) in php_class_imports(old) {
            if given.contains(&local) || cands.iter().any(|c| c.path == pair.path && c.local == local) {
                continue;
            }
            cands.push(Cand { path: pair.path.to_owned(), local, ns: now.namespace.clone() });
        }
    }
    if cands.is_empty() {
        return Vec::new();
    }
    let locals: HashSet<&str> = cands.iter().map(|c| c.local.as_str()).collect();
    let mut own: HashSet<(String, String)> = HashSet::new();
    let mut blocked: HashSet<String> = HashSet::new();
    for path in names {
        if path.rsplit('.').next() != Some("php") || files::vendored(path) {
            continue;
        }
        let Ok(source) = files::text(&root.join(path)) else { continue };
        let mentioned: Vec<String> = text::words(&source).map(|(_, w)| w).filter(|w| locals.contains(w)).map(str::to_owned).collect();
        if mentioned.is_empty() {
            continue;
        }
        match side(path, &source) {
            Some(s) if !s.broken && s.lang == Lang::Php && !files::generated(&s.source) && php_namespaces(&s.source) <= 1 => {
                for decl in &s.facts.decls {
                    if decl.parent == read::NONE && matches!(decl.kind, "class" | "type") {
                        own.insert((s.namespace.clone(), bare(s.lang, &decl.name).to_owned()));
                    }
                }
            }
            _ => blocked.extend(mentioned),
        }
    }
    let mut out = Vec::new();
    for cand in &cands {
        if blocked.contains(&cand.local) || own.contains(&(cand.ns.clone(), cand.local.clone())) {
            continue;
        }
        let Some(pair) = pairs.iter().find(|p| p.path == cand.path) else { continue };
        let Some(now) = pair.now else { continue };
        let occ = occurrences_at(now);
        let mut first_line = occ.get(&cand.local).and_then(|places| places.iter().filter(|(_, id)| php_class_use(now, *id)).min_by_key(|(line, id)| (*line, now.tree.node(*id).start))).map(|(line, _)| *line);
        // A trait taken in a class by the bare name is a use as a class too.
        for id in 0..now.tree.nodes.len() as NodeId {
            if now.tree.node(id).kind != Kind::Import || !in_class_or_function(now, id) {
                continue;
            }
            let mut any = false;
            for child in now.tree.children(id).filter(|c| now.tree.node(*c).kind == Kind::ImportName) {
                any = true;
                let original = now.tree.name(child);
                let local = now.tree.child(child, Role::Target).map_or(original, |t| now.tree.name(t));
                if local == cand.local && original == cand.local && !php_written(now, child).contains('\\') {
                    let line = now.line(now.tree.node(child).start);
                    first_line = Some(first_line.map_or(line, |f: u32| f.min(line)));
                }
            }
            if !any && now.tree.name(id) == cand.local && !php_written(now, id).contains('\\') {
                let line = now.line(now.tree.node(id).start);
                first_line = Some(first_line.map_or(line, |f: u32| f.min(line)));
            }
        }
        let Some(line) = first_line else { continue };
        out.push(Lost { path: cand.path.clone(), line, name: cand.local.clone(), was: "imported here; its `use` line is gone".to_owned(), declared_file: None, declared_line: None });
    }
    out
}

/// What a script file itself offers, apart from what a star of it follows: a name of a file that is no
/// module is not offered by that alone, though it stands at its top.
fn js_own_offers(side: &Side) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for decl in &side.facts.decls {
        if decl.parent != read::NONE {
            continue;
        }
        let name = bare(side.lang, &decl.name).to_owned();
        if decl.default {
            out.insert(name.clone());
            out.insert("default".into());
        } else if side.facts.modular && decl.public {
            out.insert(name);
        }
    }
    for name in side.facts.again.keys() {
        out.insert(name.clone());
    }
    for (alias, original) in &side.facts.renamed {
        if side.facts.again.contains_key(original) {
            out.insert(alias.clone());
        }
    }
    if let Some(whole) = &side.facts.whole {
        out.insert(bare(side.lang, whole).to_owned());
        out.insert("default".into());
    }
    out
}

/// An export a script change took from a declaration that stays there, still asked for by an import.
/// Nothing is said when the file still offers the name itself, or through a star another file gives it.
fn unexported_uses(root: &Path, base: &str, names: &[String], names_set: &HashSet<String>, pairs: &[SidePair]) -> Vec<Lost> {
    struct Cand {
        target: String,
        exported: String,
        line: u32,
    }
    let mut cands: Vec<Cand> = Vec::new();
    let mut cache: HashMap<(String, bool), TsMod> = HashMap::new();
    for pair in pairs {
        let (Some(old), Some(now)) = (pair.old, pair.now) else { continue };
        if old.lang.family() != Lang::TypeScript || now.lang.family() != Lang::TypeScript || old.broken || now.broken || files::vendored(pair.path) || files::generated(&old.source) || files::generated(&now.source) {
            continue;
        }
        let given_now = ts_gives(root, base, pair.path, false, names_set, &mut cache, &mut HashSet::new());
        if given_now.is_none() && !now.facts.stars.is_empty() {
            continue;
        }
        let own_now = js_own_offers(now);
        let offered_now = offered(now);
        let mut gone: Vec<String> = js_own_offers(old).into_iter().collect();
        gone.sort();
        for exported in gone {
            let still = own_now.contains(&exported) || given_now.as_ref().is_some_and(|g| g.contains(&exported) && !offered_now.contains(&exported));
            if still {
                continue;
            }
            let mut decl_name = old.facts.renamed.iter().find(|(alias, _)| alias == &exported).map(|(_, original)| original.clone()).unwrap_or_else(|| exported.clone());
            if exported == "default" && !old.facts.renamed.iter().any(|(alias, _)| alias == &exported) {
                decl_name = old.facts.decls.iter().find(|d| d.parent == read::NONE && d.default).map(|d| bare(old.lang, &d.name).to_owned()).or_else(|| old.facts.whole.clone()).unwrap_or_default();
            }
            if decl_name.is_empty() || !now.top.contains_key(&decl_name) {
                continue;
            }
            let line = old.top.get(&exported).copied().or_else(|| old.top.get(&decl_name).copied()).or_else(|| old.facts.again.get(&exported).copied()).or_else(|| old.facts.again.get(&decl_name).copied()).or_else(|| old.facts.decls.iter().find(|d| d.parent == read::NONE && bare(old.lang, &d.name) == decl_name.as_str()).map(|d| d.line)).unwrap_or(1);
            if !cands.iter().any(|c| c.target == pair.path && c.exported == exported) {
                cands.push(Cand { target: pair.path.to_owned(), exported, line });
            }
        }
    }
    if cands.is_empty() {
        return Vec::new();
    }
    let needles: HashSet<String> = cands.iter().flat_map(|c| text::words(&c.target).map(|(_, w)| w.to_owned())).collect();
    let mut out = Vec::new();
    for path in names {
        let end = path.rsplit('.').next().unwrap_or("");
        if !matches!(end, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts") || files::vendored(path) {
            continue;
        }
        let Ok(source) = files::text(&root.join(path)) else { continue };
        if files::generated(&source) || !text::words(&source).any(|(_, w)| needles.contains(w)) {
            continue;
        }
        let Some(importer) = side(path, &source) else { continue };
        if importer.broken || importer.lang.family() != Lang::TypeScript {
            continue;
        }
        for cand in &cands {
            if importer.path == cand.target {
                continue;
            }
            for rec in &importer.imports {
                if rec.star || rec.original.is_empty() || rec.original != cand.exported {
                    continue;
                }
                if script_file(&importer.path, &rec.module, names_set).as_deref() != Some(cand.target.as_str()) {
                    continue;
                }
                let name = if rec.original == "default" { rec.local.clone() } else { rec.original.clone() };
                out.push(Lost { path: importer.path.clone(), line: rec.line, name, was: format!("exported by {}:{}; still declared there, no longer exported", cand.target, cand.line), declared_file: None, declared_line: None });
            }
        }
    }
    out
}

/// Names used in the working files and nothing declares any more, for the
/// change since `base` in the `changed` paths of the project at `root`.
pub fn lost(root: &Path, base: &str, changed: &[String]) -> Vec<Lost> {
    struct Change {
        path: String,
        old: Option<Side>,
        now: Option<Side>,
        old_text: Option<String>,
    }
    let mut paths: Vec<String> = changed.to_vec();
    paths.sort_unstable();
    paths.dedup();
    let changes: Vec<Change> = sci_engine::parallel(&paths, |path| {
        let now = files::text(&root.join(path)).ok();
        let old = files::at(root, base, path).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned());
        let old_text = old.clone();
        // The same text at both ends, or a new file, lost nothing.
        let (old, now) = if old == now { (None, now) } else { (old, now) };
        Change { path: path.clone(), old_text, old: old.as_deref().and_then(|t| side(path, t)), now: now.as_deref().and_then(|t| side(path, t)) }
    });
    let mut prelim: Vec<Prelim> = Vec::new();
    let mut gone: Vec<Gone> = Vec::new();
    let mut gone_members: Vec<GoneMember> = Vec::new();
    let mut gone_macros: Vec<GoneMacro> = Vec::new();
    for change in &changes {
        let Some(old) = &change.old else { continue };
        if old.broken || change.now.as_ref().is_some_and(|n| n.broken) {
            continue;
        }
        if let Some(now) = &change.now {
            let old_imported = old.imported();
            let mut removed: BTreeSet<String> = old.top.keys().cloned().collect();
            removed.extend(old_imported.keys().cloned());
            let dynamic = now.lang == Lang::Python && python_dynamic(&now.source);
            if !removed.is_empty() && !dynamic {
                let uses = occurrences_at(now);
                for name in &removed {
                    let Some(lines) = uses.get(name) else { continue };
                    if !now.bare.contains(name) && !old_imported.contains_key(name) {
                        continue;
                    }
                    let imported = old_imported.contains_key(name) && !old.top.contains_key(name);
                    let declared_line = old.top.get(name).copied().or_else(|| old_imported.get(name).copied());
                    for (line, use_id) in lines {
                        if bound_at(now, name, *use_id) && !(now.lang == Lang::Python && python_late(old, now, name, *use_id)) {
                            continue;
                        }
                        prelim.push(Prelim { path: change.path.clone(), line: *line, name: name.clone(), imported, lang: now.lang, declared_line });
                    }
                }
            }
        }
        let mut old_members = tree_members(old);
        old_members.extend(decl_members(old));
        if !old_members.is_empty() {
            let now_given: HashSet<(String, String)> = change.now.as_ref().map(|n| given_of(n).into_iter().collect()).unwrap_or_default();
            for (ty, name, line) in old_members {
                if !ty.is_empty() && !name.is_empty() && !now_given.contains(&(ty.clone(), name.clone())) {
                    gone_members.push(GoneMember { target: change.path.clone(), ty, name, was: format!("declared in {}:{line}", change.path), lang: old.lang });
                }
            }
        }
        if matches!(old.lang, Lang::C | Lang::Cpp) {
            let now_macros: HashSet<String> = change.now.as_ref().map(macros_of).unwrap_or_default();
            for (name, line) in tree_macros(old) {
                if !now_macros.contains(&name) {
                    gone_macros.push(GoneMacro { target: change.path.clone(), name, was: format!("declared in {}:{line}", change.path) });
                }
            }
        }
        let offered_now: HashSet<String> = change.now.as_ref().map(offered).unwrap_or_default();
        for name in offered(old) {
            if still_offers(change.now.as_ref(), &name, &offered_now) {
                continue;
            }
            let was = if let Some(line) = old.top.get(&name) {
                format!("declared in {}:{line}", change.path)
            } else if let Some(line) = old.facts.again.get(&name) {
                format!("offered again in {}:{line}", change.path)
            } else if let Some(rec) = old.imports.iter().find(|r| r.local == name) {
                format!("offered again in {}:{}", change.path, rec.line)
            } else {
                format!("in {}", change.path)
            };
            gone.push(Gone { target: change.path.clone(), name, was, lang: old.lang });
        }
    }
    let names = text::names(root).unwrap_or_default();
    let names_set: HashSet<String> = names.iter().cloned().collect();
    let old_texts: HashMap<String, Option<String>> = changes.iter().map(|c| (c.path.clone(), c.old_text.clone())).collect();
    let written = changed_lines(root, base, &paths, &old_texts);
    let mut py_cache: HashMap<(String, bool), PyMod> = HashMap::new();
    let mut ts_cache: HashMap<(String, bool), TsMod> = HashMap::new();
    let mut spoken: HashMap<String, HashSet<String>> = HashMap::new();
    let mut ut4: Vec<Lost> = Vec::new();
    for change in &changes {
        let Some(now) = &change.now else { continue };
        if now.broken || now.path.ends_with(".pyi") || now.path.ends_with(".ipynb") {
            continue;
        }
        if now.lang == Lang::Python {
            for rec in &now.imports {
                if rec.star || rec.original.is_empty() || !in_changed(&written, &change.path, rec.line) {
                    continue;
                }
                let Some(target) = python_file(&change.path, &rec.module, &names_set).filter(|t| rooted(&change.path, &rec.module, t)) else { continue };
                // Written there in any way, private or left out of `__all__`, it can be imported.
                if speaks_of(root, &target, &rec.original, &mut spoken) {
                    continue;
                }
                if target == change.path || has_submodule(&change.path, &rec.module, &rec.original, &target, &names_set) {
                    continue;
                }
                let Some(given_now) = star_gives(root, base, &target, false, &names_set, &mut py_cache, &mut HashSet::new()) else { continue };
                if given_now.contains(&rec.original) {
                    continue;
                }
                if matches!(py_cache.get(&(target.clone(), false)), Some(PyMod::Go { getattr: true, .. })) {
                    continue;
                }
                let Some(given_base) = star_gives(root, base, &target, true, &names_set, &mut py_cache, &mut HashSet::new()) else { continue };
                if given_base.contains(&rec.original) || matches!(py_cache.get(&(target.clone(), true)), Some(PyMod::Go { getattr: true, .. })) {
                    continue;
                }
                ut4.push(Lost { path: change.path.clone(), line: rec.line, name: rec.original.clone(), was: format!("imported from {target}, which does not give it"), declared_file: None, declared_line: None });
            }
            let silent = now.imports.iter().any(|r| r.bare_star) || python_dynamic(&now.source);
            if !silent {
                let future = now.source.contains("from __future__ import annotations");
                for (name, places) in occurrences_at(now) {
                    if builtin(now.lang).contains(&name.as_str()) || MORE_BUILTINS.contains(&name.as_str()) {
                        continue;
                    }
                    if name.starts_with("__") && name.ends_with("__") && name.len() > 4 {
                        continue;
                    }
                    if change.old.as_ref().is_some_and(|old| old.top.contains_key(&name) || old.imported().contains_key(&name)) {
                        continue;
                    }
                    for (line, use_id) in places {
                        if !in_changed(&written, &change.path, line) {
                            continue;
                        }
                        if bound_at(now, &name, use_id) {
                            continue;
                        }
                        if now.tree.node(use_id).kind == Kind::Type && future {
                            continue;
                        }
                        if in_nameerror_try(now, use_id) || in_type_checking(now, use_id) {
                            continue;
                        }
                        ut4.push(Lost { path: change.path.clone(), line, name: name.clone(), was: "declared nowhere".to_owned(), declared_file: None, declared_line: None });
                    }
                }
            }
        } else if now.lang.family() == Lang::TypeScript {
            for rec in &now.imports {
                if rec.star || rec.again || rec.original.is_empty() || rec.original == "default" || !in_changed(&written, &change.path, rec.line) {
                    continue;
                }
                if now.source.lines().nth(rec.line.saturating_sub(1) as usize).is_some_and(|l| l.contains("require(")) {
                    continue;
                }
                let Some(target) = script_file(&change.path, &rec.module, &names_set) else { continue };
                if target.ends_with(".d.ts") || target.ends_with(".json") || typed_beside(&target, &names_set) || speaks_of(root, &target, &rec.original, &mut spoken) {
                    continue;
                }
                let Some(given_now) = ts_gives(root, base, &target, false, &names_set, &mut ts_cache, &mut HashSet::new()) else { continue };
                if given_now.contains(&rec.original) {
                    continue;
                }
                let Some(given_base) = ts_gives(root, base, &target, true, &names_set, &mut ts_cache, &mut HashSet::new()) else { continue };
                if given_base.contains(&rec.original) {
                    continue;
                }
                ut4.push(Lost { path: change.path.clone(), line: rec.line, name: rec.original.clone(), was: format!("imported from {target}, which does not give it"), declared_file: None, declared_line: None });
            }
        }
    }
    // A Swift name of a module, or a Kotlin name of a package, taken out while
    // another file of that module or package still uses it.
    let mut sk_out: Vec<Lost> = Vec::new();
    {
        struct SkCand {
            name: String,
            from: String,
            line: u32,
            from_module: String,
            from_pkg: String,
        }
        struct SkStat {
            ty: String,
            member: String,
            from: String,
            line: u32,
            from_module: String,
        }
        let by_path: HashMap<&str, &Change> = changes.iter().map(|c| (c.path.as_str(), c)).collect();
        let base_in_if = |using: &Side, name: &str| -> bool {
            let Some(change) = by_path.get(using.path.as_str()) else { return true };
            match &change.old_text {
                None => false,
                Some(text) if text == &using.source => true,
                Some(_) => match &change.old {
                    Some(old) if !old.broken => occurrences_at(old).get(name).is_some_and(|places| places.iter().any(|(_, at)| sk_in_preproc(old, *at))),
                    _ => true,
                },
            }
        };
        let base_in_if_member = |using: &Side, ty: &str, member: &str| -> bool {
            let Some(change) = by_path.get(using.path.as_str()) else { return true };
            match &change.old_text {
                None => false,
                Some(text) if text == &using.source => true,
                Some(_) => match &change.old {
                    Some(old) if !old.broken => sk_member_uses(old, ty, member).iter().any(|(_, at)| sk_in_preproc(old, *at)),
                    _ => true,
                },
            }
        };
        for lang in [Lang::Swift, Lang::Kotlin] {
            let swift = lang == Lang::Swift;
            let mut cands: Vec<SkCand> = Vec::new();
            let mut stats: Vec<SkStat> = Vec::new();
            for change in &changes {
                let Some(old) = &change.old else { continue };
                if old.lang != lang || old.broken {
                    continue;
                }
                if change.now.as_ref().is_some_and(|now| now.broken || files::generated(&now.source)) {
                    continue;
                }
                if files::vendored(&change.path) || files::generated(&old.source) {
                    continue;
                }
                if lang == Lang::Kotlin && change.now.as_ref().is_some_and(|now| now.package != old.package) {
                    continue;
                }
                let from_module = if swift {
                    let Some(found) = swift_module(&change.path, &names_set) else { continue };
                    found
                } else {
                    String::new()
                };
                let now_top: BTreeMap<String, u32> = change.now.as_ref().map(|now| sk_top(now)).unwrap_or_default();
                for (name, line) in sk_top(old) {
                    if now_top.contains_key(&name) {
                        continue;
                    }
                    if swift && name.chars().count() < 3 {
                        continue;
                    }
                    cands.push(SkCand { name, from: change.path.clone(), line, from_module: from_module.clone(), from_pkg: old.package.clone() });
                }
                if swift {
                    let now_members: HashSet<(String, String)> = change
                        .now
                        .as_ref()
                        .map(|now| sk_members_of(now, true).into_iter().map(|(ty, member, _)| (ty, member)).collect())
                        .unwrap_or_default();
                    let mut seen_stat: HashSet<(String, String)> = HashSet::new();
                    for (ty, member, line) in sk_members_of(old, true) {
                        if now_members.contains(&(ty.clone(), member.clone())) || !seen_stat.insert((ty.clone(), member.clone())) {
                            continue;
                        }
                        if member.chars().count() < 3 {
                            continue;
                        }
                        stats.push(SkStat { ty, member, from: change.path.clone(), line, from_module: from_module.clone() });
                    }
                }
            }
            if cands.is_empty() && stats.is_empty() {
                continue;
            }
            let mut words: HashSet<String> = HashSet::new();
            for cand in &cands {
                words.insert(cand.name.clone());
            }
            for stat in &stats {
                words.insert(stat.ty.clone());
                words.insert(stat.member.clone());
            }
            let lang_paths: Vec<&String> = names
                .iter()
                .filter(|p| {
                    if files::vendored(p) {
                        return false;
                    }
                    let end = p.rsplit('.').next().unwrap_or("");
                    match lang {
                        Lang::Swift => end == "swift",
                        _ => end == "kt" || end == "kts" || end == "java",
                    }
                })
                .collect();
            let scanned: Vec<(Option<Side>, bool)> = sci_engine::parallel(&lang_paths, |path| {
                let path = *path;
                let Ok(text) = files::text(&root.join(path)) else {
                    // A file the change deleted declares nothing now.
                    return (None, !by_path.get(path.as_str()).is_some_and(|c| c.now.is_none()));
                };
                if !text::words(&text).any(|(_, w)| words.contains(w)) {
                    return (None, false);
                }
                match side(path, &text) {
                    Some(found) if !found.broken => (Some(found), false),
                    _ => (None, true),
                }
            });
            if scanned.iter().any(|(_, blind)| *blind) {
                continue;
            }
            let sides: Vec<Side> = scanned.into_iter().filter_map(|(found, _)| found).collect();
            let mut reexported_sets: HashSet<(String, String)> = HashSet::new();
            if swift {
                for found in &sides {
                    let Some(module) = swift_module(&found.path, &names_set) else { continue };
                    let from = module.rsplit('/').next().unwrap_or("");
                    if from.is_empty() {
                        continue;
                    }
                    for line in found.source.lines() {
                        let Some(rest) = line.trim_start().strip_prefix("@_exported import") else { continue };
                        let mut words = text::words(rest);
                        let mut first = words.next().map_or("", |(_, w)| w);
                        while matches!(first, "struct" | "class" | "enum" | "protocol" | "typealias" | "actor") {
                            first = words.next().map_or("", |(_, w)| w);
                        }
                        let to = first.split('.').next().unwrap_or("");
                        if !to.is_empty() {
                            reexported_sets.insert((from.to_owned(), to.to_owned()));
                        }
                    }
                }
            }
            let mut any_now: HashSet<String> = HashSet::new();
            for found in &sides {
                any_now.extend(sk_any_names(found));
            }
            let mut occ_cache: HashMap<String, BTreeMap<String, Vec<(u32, NodeId)>>> = HashMap::new();
            let mut bound_cache: HashMap<String, HashMap<NodeId, HashSet<String>>> = HashMap::new();
            for cand in &cands {
                if any_now.contains(&cand.name) {
                    continue;
                }
                let from_target = cand.from_module.rsplit('/').next().unwrap_or("").to_owned();
                for using in &sides {
                    if using.path == cand.from || files::generated(&using.source) {
                        continue;
                    }
                    if swift {
                        let Some(using_module) = swift_module(&using.path, &names_set) else { continue };
                        if !swift_sees(using, &using_module, &cand.from_module, &reexported_sets) {
                            continue;
                        }
                        // An import of another module that gives this name from elsewhere binds it here.
                        // A framework import alone does not bind it: the base declared it in this module.
                        if using.imports.iter().any(|r| r.local == cand.name && !(r.module == from_target.as_str() && !r.original.is_empty())) {
                            continue;
                        }
                    } else {
                        if using.lang != Lang::Kotlin {
                            continue;
                        }
                        if using.package != cand.from_pkg && !using.imports.iter().any(|r| r.module == cand.from_pkg && (r.original == "*" || r.original == cand.name)) {
                            continue;
                        }
                        if using.imports.iter().any(|r| r.original == "*" && r.module != cand.from_pkg) {
                            continue;
                        }
                        if using.imports.iter().any(|r| r.local == cand.name && !(r.module == cand.from_pkg.as_str() && r.original == cand.name.as_str())) {
                            continue;
                        }
                    }
                    let occ = occ_cache.entry(using.path.clone()).or_insert_with(|| occurrences_at(using));
                    let Some(places) = occ.get(&cand.name) else { continue };
                    for (line, use_id) in places {
                        let sets = bound_cache.entry(using.path.clone()).or_insert_with(|| sk_bound(using));
                        if sk_bound_at(using, sets, &cand.name, *use_id) {
                            continue;
                        }
                        if swift && sk_in_preproc(using, *use_id) && base_in_if(using, &cand.name) {
                            continue;
                        }
                        sk_out.push(Lost {
                            path: using.path.clone(),
                            line: *line,
                            name: cand.name.clone(),
                            was: format!("declared in {}:{}", cand.from, cand.line),
                            declared_file: Some(cand.from.clone()),
                            declared_line: Some(cand.line),
                        });
                    }
                }
            }
            if swift && !stats.is_empty() {
                let nows: Vec<Now> = sides.iter().map(|found| now_of(found, true)).collect();
                let all_refs: Vec<&Now> = nows.iter().collect();
                let mut declared: HashSet<(String, String)> = HashSet::new();
                let mut type_names: HashSet<String> = HashSet::new();
                for found in &sides {
                    for (ty, member, _) in sk_members_of(found, false) {
                        declared.insert((ty, member));
                    }
                    for id in 0..found.tree.nodes.len() as NodeId {
                        let node = found.tree.node(id);
                        if node.kind == Kind::Class && node.op != Op::Impl && node.op != Op::Namespace {
                            let name = last_seg(found.tree.name(id));
                            if !name.is_empty() {
                                type_names.insert(name);
                            }
                        }
                    }
                }
                for stat in &stats {
                    if !type_names.contains(&stat.ty) || declared.contains(&(stat.ty.clone(), stat.member.clone())) {
                        continue;
                    }
                    if gives_member(&all_refs, &stat.ty, &stat.member, Lang::Swift, &HashSet::new()) != Some(false) {
                        continue;
                    }
                    let from_target = stat.from_module.rsplit('/').next().unwrap_or("").to_owned();
                    for using in &sides {
                        if using.path == stat.from || files::generated(&using.source) {
                            continue;
                        }
                        let Some(using_module) = swift_module(&using.path, &names_set) else { continue };
                        if !swift_sees(using, &using_module, &stat.from_module, &reexported_sets) {
                            continue;
                        }
                        if using.imports.iter().any(|r| r.local == stat.ty && r.module != from_target.as_str()) {
                            continue;
                        }
                        let places = sk_member_uses(using, &stat.ty, &stat.member);
                        if places.is_empty() {
                            continue;
                        }
                        let sets = bound_cache.entry(using.path.clone()).or_insert_with(|| sk_bound(using));
                        for (line, use_id) in places {
                            if sk_bound_at(using, sets, &stat.ty, use_id) {
                                continue;
                            }
                            if sk_in_preproc(using, use_id) && base_in_if_member(using, &stat.ty, &stat.member) {
                                continue;
                            }
                            sk_out.push(Lost {
                                path: using.path.clone(),
                                line,
                                name: format!("{}.{}", stat.ty, stat.member),
                                was: format!("declared in {}:{}", stat.from, stat.line),
                                declared_file: Some(stat.from.clone()),
                                declared_line: Some(stat.line),
                            });
                        }
                    }
                }
            }
        }
    }
    let pairs: Vec<SidePair> = changes.iter().map(|c| SidePair { path: &c.path, old: c.old.as_ref(), now: c.now.as_ref() }).collect();
    let php_types = php_type_uses(root, &names, &pairs);
    let php_uses = php_use_gone(root, &names, &pairs);
    let unexported = unexported_uses(root, base, &names, &names_set, &pairs);
    // What a module gives as a member, `module.exports = { dbl }`, is looked for below.
    let module_gone = || {
        changes.iter().any(|c| match (&c.old_text, &c.old, &c.now) {
            (Some(text), Some(old), Some(now)) if !old.broken && !now.broken => match now.lang {
                Lang::Python => old.top.keys().any(|n| !now.top.contains_key(n)),
                lang if lang.family() == Lang::TypeScript => matches!((js_gives(text), js_gives(&now.source)), (Some(then), Some(now)) if !then.is_subset(&now)),
                _ => false,
            },
            _ => false,
        })
    };
    if prelim.is_empty() && gone.is_empty() && gone_members.is_empty() && gone_macros.is_empty() && ut4.is_empty() && sk_out.is_empty() && php_types.is_empty() && php_uses.is_empty() && unexported.is_empty() && !module_gone() {
        return Vec::new();
    }
    let seek = Seek::new(&prelim, &gone, &gone_members, &gone_macros);
    let now_sides: HashMap<&str, &Side> = changes.iter().filter_map(|c| c.now.as_ref().map(|n| (c.path.as_str(), n))).collect();
    let old_sides: HashMap<&str, &Side> = changes.iter().filter_map(|c| c.old.as_ref().map(|o| (c.path.as_str(), o))).collect();
    let then_names: HashSet<String> = if gone.is_empty() { HashSet::new() } else { let mut then = names_set.clone(); then.extend(base_names(root, base)); then };
    let rich = !gone_members.is_empty() || !gone_macros.is_empty() || gone.iter().any(|g| g.lang == Lang::Rust);
    let header_names: HashSet<String> = gone_macros.iter().filter(|g| is_header(&g.target)).map(|g| g.target.rsplit('/').next().unwrap_or("").to_owned()).collect();
    let macro_names: HashSet<String> = gone_macros.iter().map(|g| g.name.clone()).collect();
    let scanned: Vec<(Option<Now>, bool, bool)> = sci_engine::parallel(&names, |path| {
        if let Some(found) = now_sides.get(path.as_str()).and_then(|s| (!s.broken).then_some(s)) {
            return (Some(now_of(found, rich)), false, false);
        }
        if files::vendored(path) || files::foreign(root, path) {
            return (None, false, false);
        }
        let Ok(source) = files::text(&root.join(path)) else { return (None, false, false) };
        if !seek.speaks(path, &source) {
            return (None, false, false);
        }
        match side(path, &source).filter(|s| !s.broken) {
            Some(found) => (Some(now_of(&found, rich)), false, false),
            None => {
                let macro_blind = is_c_file(path) && (defined_text(&source, Lang::C).iter().any(|n| macro_names.contains(n)) || textually_includes(&source, &header_names));
                (None, true, macro_blind)
            }
        }
    });
    let mut member_blind = scanned.iter().any(|(_, blind, _)| *blind);
    let macro_blind = scanned.iter().any(|(_, _, blind)| *blind);
    let files_now: Vec<Now> = scanned.into_iter().filter_map(|(found, _, _)| found).collect();
    let mut top_now: HashMap<String, Vec<(String, u32, Lang)>> = HashMap::new();
    let mut any_now: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut packages: HashMap<String, String> = HashMap::new();
    let mut globals_now: HashSet<String> = HashSet::new();
    for now in &files_now {
        packages.insert(now.path.clone(), now.package.clone());
        globals_now.extend(now.globals.iter().cloned());
        if let Some(lang) = now.lang {
            for (name, line) in &now.top_decls {
                top_now.entry(name.clone()).or_default().push((now.path.clone(), *line, lang));
            }
        }
        for name in &now.any_decls {
            any_now.entry(name.clone()).or_default().insert(now.path.clone());
        }
    }
    let mut out: Vec<Lost> = Vec::new();
    for put in &prelim {
        let now = now_sides.get(put.path.as_str()).copied();
        let lang = put.lang;
        if matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Rust) {
            if now.is_some_and(opens) {
                continue;
            }
        }
        if builtin(lang).contains(&put.name.as_str()) || globals_now.contains(&put.name) {
            continue;
        }
        let shared = match lang {
            Lang::Go => any_now.get(&put.name).is_some_and(|ps| ps.iter().any(|p| folder(p) == folder(&put.path))),
            Lang::Java | Lang::Kotlin => {
                let package = packages.get(&put.path).map_or("", String::as_str);
                any_now.get(&put.name).is_some_and(|ps| {
                    ps.iter().any(|p| {
                        if package.is_empty() {
                            folder(p) == folder(&put.path)
                        } else {
                            packages.get(p).is_some_and(|q| q == package)
                        }
                    })
                })
            }
            Lang::CSharp | Lang::Swift | Lang::Php | Lang::Ruby => any_now.contains_key(&put.name),
            Lang::C | Lang::Cpp => any_now.get(&put.name).is_some_and(|ps| ps.iter().any(|p| is_header(p))),
            _ => false,
        };
        if shared {
            continue;
        }
        let was = if put.imported { "imported here".to_owned() } else { "declared here".to_owned() };
        out.push(Lost { path: put.path.clone(), line: put.line, name: put.name.clone(), was: with_now(&was, &put.name, &top_now, lang), declared_file: put.declared_line.map(|_| put.path.clone()), declared_line: put.declared_line });
    }
    for lost_name in &gone {
        for now in &files_now {
            if now.path == lost_name.target {
                continue;
            }
            let Some(lang) = now.lang else { continue };
            if lang.family() != lost_name.lang.family() {
                continue;
            }
            for rec in &now.imports {
                if rec.original != lost_name.name || rec.star {
                    continue;
                }
                let resolved = import_target(&now.path, &rec.module, lang.family(), &lost_name.target, &names_set, &then_names, &now_sides, &old_sides);
                if resolved.as_deref() != Some(lost_name.target.as_str()) {
                    continue;
                }
                let name = if rec.original == "default" { rec.local.clone() } else { rec.original.clone() };
                let (declared_file, declared_line) = declared(&lost_name.was);
                out.push(Lost { path: now.path.clone(), line: rec.line, name, was: with_now(&lost_name.was, &lost_name.name, &top_now, lang), declared_file, declared_line });
            }
        }
    }
    // A name a star import gave at the base, through the file it stars.
    for now in &files_now {
        if now.lang != Some(Lang::Python) {
            continue;
        }
        let stars: Vec<&ImportRec> = now.imports.iter().filter(|r| r.bare_star).collect();
        if stars.is_empty() {
            continue;
        }
        let mut targets: Vec<String> = Vec::new();
        let mut whole = true;
        for rec in &stars {
            match python_file(&now.path, &rec.module, &names_set).or_else(|| python_file(&now.path, &rec.module, &then_names)) {
                Some(target) => targets.push(target),
                None => {
                    whole = false;
                    break;
                }
            }
        }
        if !whole {
            continue;
        }
        let mut given_now: HashSet<String> = HashSet::new();
        let mut given_base: HashSet<String> = HashSet::new();
        let mut known = true;
        for target in &targets {
            match star_gives(root, base, target, false, &names_set, &mut py_cache, &mut HashSet::new()) {
                Some(set) => given_now.extend(set),
                None => {
                    known = false;
                    break;
                }
            }
            match star_gives(root, base, target, true, &names_set, &mut py_cache, &mut HashSet::new()) {
                Some(set) => given_base.extend(set),
                None => {
                    known = false;
                    break;
                }
            }
        }
        if !known {
            continue;
        }
        let lost_star: Vec<String> = given_base.difference(&given_now).cloned().collect();
        if lost_star.is_empty() {
            continue;
        }
        let loaded: Option<Side> = if now_sides.contains_key(now.path.as_str()) {
            None
        } else {
            files::text(&root.join(&now.path)).ok().and_then(|t| side(&now.path, &t))
        };
        let Some(side_b) = loaded.as_ref().or_else(|| now_sides.get(now.path.as_str()).copied()) else { continue };
        if side_b.broken || python_dynamic(&side_b.source) {
            continue;
        }
        let uses = occurrences_at(side_b);
        for name in &lost_star {
            if builtin(Lang::Python).contains(&name.as_str()) {
                continue;
            }
            let Some(places) = uses.get(name) else { continue };
            let was = gone.iter().find(|g| g.name == *name && targets.contains(&g.target)).or_else(|| gone.iter().find(|g| g.name == *name)).map(|g| g.was.clone()).unwrap_or_else(|| format!("in {}", targets[0]));
            let (declared_file, declared_line) = declared(&was);
            for (line, use_id) in places {
                if bound_at(side_b, name, *use_id) {
                    continue;
                }
                out.push(Lost { path: now.path.clone(), line: *line, name: name.clone(), was: with_now(&was, name, &top_now, Lang::Python), declared_file: declared_file.clone(), declared_line });
            }
        }
    }
    // A function of a module called by its path: `util::beta(3)`.
    for lost_name in &gone {
        if lost_name.lang != Lang::Rust {
            continue;
        }
        for now in &files_now {
            if now.lang != Some(Lang::Rust) {
                continue;
            }
            for (module, member, line, written) in &now.path_uses {
                if member != &lost_name.name || import_target(&now.path, module, Lang::Rust, &lost_name.target, &names_set, &then_names, &now_sides, &old_sides).as_deref() != Some(lost_name.target.as_str()) {
                    continue;
                }
                let (declared_file, declared_line) = declared(&lost_name.was);
                out.push(Lost { path: now.path.clone(), line: *line, name: written.clone(), was: with_now(&lost_name.was, &lost_name.name, &top_now, Lang::Rust), declared_file, declared_line });
            }
        }
    }
    // Bases may stand in files that name neither the type nor the member.
    let mut extra_now: Vec<Now> = Vec::new();
    if !gone_members.is_empty() && !member_blind {
        let mut lineage: HashSet<String> = gone_members.iter().map(|g| g.ty.clone()).collect();
        let mut sought: HashSet<String> = HashSet::new();
        loop {
            let mut fresh: HashSet<String> = HashSet::new();
            for now in files_now.iter().chain(&extra_now) {
                let Some(lang) = now.lang else { continue };
                for t in &now.types {
                    if t.declaration && lineage.contains(&t.name) {
                        for base in &t.bases {
                            if !lineage.contains(base) && !sought.contains(base) && !crate::frames::plain_for(lang, base) {
                                fresh.insert(base.clone());
                            }
                        }
                    }
                }
            }
            if fresh.is_empty() {
                break;
            }
            sought.extend(fresh.iter().cloned());
            lineage.extend(fresh.iter().cloned());
            let known_paths: HashSet<String> = files_now.iter().chain(&extra_now).map(|f| f.path.clone()).collect();
            let extra_scanned: Vec<(Option<Now>, bool)> = sci_engine::parallel(&names, |path| {
                if known_paths.contains(path.as_str()) {
                    return (None, false);
                }
                if let Some(found) = now_sides.get(path.as_str()).and_then(|s| (!s.broken).then_some(s)) {
                    return (Some(now_of(found, rich)), false);
                }
                if files::vendored(path) || files::foreign(root, path) {
                    return (None, false);
                }
                let Ok(source) = files::text(&root.join(path)) else { return (None, false) };
                if !text::words(&source).any(|(_, w)| fresh.contains(w)) {
                    return (None, false);
                }
                match side(path, &source).filter(|s| !s.broken) {
                    Some(found) => (Some(now_of(&found, rich)), false),
                    None => (None, true),
                }
            });
            for (found, blind) in extra_scanned {
                if blind {
                    member_blind = true;
                }
                if let Some(found) = found {
                    extra_now.push(found);
                }
            }
            if member_blind {
                break;
            }
        }
    }
    let all_now: Vec<&Now> = files_now.iter().chain(&extra_now).collect();
    if !member_blind && !gone_members.is_empty() {
        let changed_set: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let mut members = gone_members.clone();
        members.sort_by(|a, b| (a.ty.as_str(), a.name.as_str(), a.target.as_str(), a.lang.family()).cmp(&(b.ty.as_str(), b.name.as_str(), b.target.as_str(), b.lang.family())));
        let mut seen_members: HashSet<(String, String, Lang)> = HashSet::new();
        members.retain(|m| seen_members.insert((m.ty.clone(), m.name.clone(), m.lang.family())));
        for g in &members {
            let mut primaries: Vec<(&Now, &TypeNow)> = Vec::new();
            for f in &all_now {
                if f.lang.map(|l| l.family()) != Some(g.lang.family()) {
                    continue;
                }
                for t in &f.types {
                    if t.declaration && !t.partial && t.name == g.ty {
                        primaries.push((*f, t));
                    }
                }
            }
            let partial_group = primaries.is_empty();
            if partial_group {
                for f in &all_now {
                    if f.lang.map(|l| l.family()) != Some(g.lang.family()) {
                        continue;
                    }
                    for t in &f.types {
                        if t.declaration && t.partial && t.name == g.ty {
                            primaries.push((*f, t));
                        }
                    }
                }
            }
            if primaries.is_empty() || (!partial_group && primaries.len() != 1) {
                continue;
            }
            if partial_group {
                if !primaries.iter().any(|(f, _)| changed_set.contains(f.path.as_str())) {
                    continue;
                }
            } else if !changed_set.contains(primaries[0].0.path.as_str()) {
                continue;
            }
            if all_now.iter().filter(|f| f.lang.map(|l| l.family()) == Some(g.lang.family())).flat_map(|f| f.types.iter()).any(|t| t.name == g.ty && t.dynamic) {
                continue;
            }
            if all_now.iter().filter(|f| f.lang.map(|l| l.family()) == Some(g.lang.family())).any(|f| f.given.iter().any(|(t, m)| t == &g.ty && matches!(m.as_str(), "__getattr__" | "method_missing" | "__callStatic" | "respond_to" | "respond_to_missing"))) {
                continue;
            }
            if gives_member(&all_now, &g.ty, &g.name, g.lang, &HashSet::new()) != Some(false) || member_silenced(&all_now, &g.ty, &g.name, g.lang) {
                continue;
            }
            let (declared_file, declared_line) = declared(&g.was);
            let mut chains: HashMap<String, Option<HashSet<String>>> = HashMap::new();
            for f in &all_now {
                if f.lang.map(|l| l.family()) != Some(g.lang.family()) {
                    continue;
                }
                for (seg, member, line, written) in &f.member_uses {
                    if seg == &g.ty && member == &g.name {
                        out.push(Lost { path: f.path.clone(), line: *line, name: written.clone(), was: g.was.clone(), declared_file: declared_file.clone(), declared_line });
                    }
                }
                // Called from inside the type itself, or imported by name
                // from it: `import static pkg.Helper.gamma`, `using static`.
                for (inside, member, line, written) in &f.inner_uses {
                    if inside == &g.ty && member == &g.name {
                        out.push(Lost { path: f.path.clone(), line: *line, name: written.clone(), was: g.was.clone(), declared_file: declared_file.clone(), declared_line });
                    }
                }
                for (seg, member, line, written) in &f.typed_uses {
                    if seg == &g.ty && member == &g.name {
                        out.push(Lost { path: f.path.clone(), line: *line, name: written.clone(), was: g.was.clone(), declared_file: declared_file.clone(), declared_line });
                    }
                }
                // Through a type under `g.ty`, when every base is in the project
                // and none of them gives the member any more.
                for (seg, member, line, written) in f.member_uses.iter().chain(&f.typed_uses) {
                    // One the type had itself is told with its own line.
                    if seg != &g.ty && member == &g.name && !members.iter().any(|m| &m.ty == seg && m.name == g.name) {
                        let chain = chains.entry(seg.clone()).or_insert_with(|| base_chain(&all_now, seg, g.lang));
                        if chain.as_ref().is_some_and(|c| c.contains(&g.ty))
                            && gives_member(&all_now, seg, member, g.lang, &HashSet::new()) == Some(false)
                            && !member_silenced(&all_now, seg, member, g.lang)
                        {
                            out.push(Lost { path: f.path.clone(), line: *line, name: written.clone(), was: g.was.clone(), declared_file: declared_file.clone(), declared_line });
                        }
                    }
                }
                for rec in &f.imports {
                    let last = rec.module.rsplit('.').next().unwrap_or("");
                    let named = rec.original == g.name && last == g.ty.as_str();
                    let starred = rec.star && rec.statik && last == g.ty.as_str();
                    if (named || starred) && static_target(&rec.module, &g.target, &g.ty, &now_sides, &names_set) {
                        out.push(Lost { path: f.path.clone(), line: rec.line, name: g.name.clone(), was: g.was.clone(), declared_file: declared_file.clone(), declared_line });
                    }
                }
            }
        }
    }
    if !macro_blind && !gone_macros.is_empty() {
        let build = build_defines(root, &names);
        let mut macros = gone_macros.clone();
        macros.sort_by(|a, b| (a.target.as_str(), a.name.as_str()).cmp(&(b.target.as_str(), b.name.as_str())));
        let mut seen_macros: HashSet<(String, String)> = HashSet::new();
        macros.retain(|m| seen_macros.insert((m.target.clone(), m.name.clone())));
        for g in &macros {
            if build.contains(&g.name) {
                continue;
            }
            let defined = all_now.iter().any(|f| f.macros.contains(&g.name) || f.more_names.contains(&g.name) || f.any_decls.iter().any(|d| d == &g.name));
            if defined {
                continue;
            }
            let (declared_file, declared_line) = declared(&g.was);
            let header = is_header(&g.target);
            for f in &all_now {
                let Some(lang) = f.lang else { continue };
                if lang.family() != Lang::C {
                    continue;
                }
                if !header && f.path != g.target && !includes_target(&f.path, &f.modules, &g.target) {
                    continue;
                }
                for (name, line) in &f.bare_uses {
                    if name == &g.name {
                        out.push(Lost { path: f.path.clone(), line: *line, name: g.name.clone(), was: g.was.clone(), declared_file: declared_file.clone(), declared_line });
                    }
                }
            }
        }
    }
    // A Go name taken from its package, still used bare in the package or as
    // `pkg.Name` from a file that imports the package.
    {
        let mut folder_now: HashMap<String, GoFolder> = HashMap::new();
        let mut folder_base: HashMap<String, Vec<GoBase>> = HashMap::new();
        let mut bound_cache: HashMap<String, HashMap<NodeId, HashSet<String>>> = HashMap::new();
        let go_folders: HashSet<String> = names.iter().filter(|p| p.ends_with(".go")).map(|p| folder(p).to_owned()).collect();
        for change in &changes {
            let Some(old) = &change.old else { continue };
            if old.lang != Lang::Go || old.broken || old.package.is_empty() {
                continue;
            }
            if change.now.as_ref().is_some_and(|n| n.broken || n.package != old.package) {
                continue;
            }
            if files::vendored(&change.path) || files::generated(&old.source) {
                continue;
            }
            if change.now.as_ref().is_some_and(|n| files::generated(&n.source)) {
                continue;
            }
            let changed_file = change.path.rsplit('/').next().unwrap_or(&change.path);
            if changed_file.starts_with('_') || changed_file.starts_with('.') {
                continue;
            }
            let dir = folder(&change.path).to_owned();
            let now_folder = folder_now.entry(dir.clone()).or_insert_with(|| go_folder_now(root, &names_set, &dir));
            if now_folder.blind {
                continue;
            }
            let mut now_names: HashSet<String> = HashSet::new();
            for s in now_folder.sides.values() {
                if s.package == old.package {
                    now_names.extend(go_top(s).keys().cloned());
                }
            }
            let old_top = go_top(old);
            let f_old = go_build(&change.path, &old.source);
            let f_now = change.now.as_ref().and_then(|n| go_build(&change.path, &n.source));
            let f_build = match (&f_old, &f_now) {
                (Some(a), Some(b)) if a != b => Some(format!("{a}|{b}")),
                (Some(a), _) => Some(a.clone()),
                (_, Some(b)) => Some(b.clone()),
                _ => None,
            };
            for (name, line) in &old_top {
                if now_names.contains(name) || builtin(Lang::Go).contains(&name.as_str()) {
                    continue;
                }
                let exported = go_exported(name);
                let mut places: Vec<(String, u32)> = Vec::new();
                let mut word_files: Vec<(String, Side)> = Vec::new();
                if exported {
                    for path in &names {
                        if !path.ends_with(".go") || path == &change.path || files::vendored(path) || files::foreign(root, path) {
                            continue;
                        }
                        let Ok(text) = files::text(&root.join(path)) else { continue };
                        if !text::words(&text).any(|(_, w)| w == name.as_str()) {
                            continue;
                        }
                        let Some(s) = side(path, &text) else { continue };
                        if s.broken {
                            continue;
                        }
                        let top = go_top(&s);
                        if let Some(at) = top.get(name) {
                            places.push((path.clone(), *at));
                        }
                        word_files.push((path.clone(), s));
                    }
                }
                let was = go_was(&change.path, *line, &places);
                let base_files = folder_base.entry(dir.clone()).or_insert_with(|| go_folder_base(root, base, &dir, &names_set, &paths));
                for (upath, uside) in &now_folder.sides {
                    if upath == &change.path || uside.package != old.package || files::generated(&uside.source) {
                        continue;
                    }
                    let ufile = upath.rsplit('/').next().unwrap_or(upath);
                    if ufile.starts_with('_') || ufile.starts_with('.') {
                        continue;
                    }
                    let imports = go_imports(uside);
                    if imports.iter().any(|r| r.alias.as_deref() == Some("*")) {
                        continue;
                    }
                    let u_build = go_build(upath, &uside.source);
                    if f_build.is_some() || u_build.is_some() {
                        let other = go_other_declared(base_files, &change.path, &old.package, name);
                        if go_tagged(&f_build, &u_build, other) {
                            continue;
                        }
                    }
                    let sets = bound_cache.entry(upath.clone()).or_insert_with(|| go_bound(uside));
                    let mut locals: HashSet<String> = HashSet::new();
                    for rec in &imports {
                        match &rec.alias {
                            Some(a) if a.as_str() != "*" && a.as_str() != "_" => {
                                locals.insert(a.clone());
                            }
                            None => {
                                if let Some(last) = rec.path.rsplit('.').next() {
                                    locals.insert(last.to_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                    for (uline, use_id) in go_bare(uside, name) {
                        if go_bound_at(uside, sets, name, use_id) {
                            continue;
                        }
                        if uside.tree.node(use_id).kind == Kind::Name && locals.contains(name) {
                            let parent = uside.parents.get(use_id as usize).copied().unwrap_or(u32::MAX);
                            if parent != u32::MAX && uside.tree.node(parent).kind == Kind::Member && uside.tree.node(use_id).role == Role::Object {
                                continue;
                            }
                        }
                        out.push(Lost { path: upath.clone(), line: uline, name: name.clone(), was: was.clone(), declared_file: Some(change.path.clone()), declared_line: Some(*line) });
                    }
                }
                if exported {
                    // An import is kept with dots for its slashes: `example.com/mini` is cut at both on both sides.
                    let cut = |s: &str| -> Vec<String> { s.split(['/', '.']).filter(|s| !s.is_empty()).map(str::to_owned).collect() };
                    let target_segs = go_target_segs(root, &names_set, &dir).map(|ts| cut(&ts.join("/")));
                    let dir_segs = cut(&dir);
                    let base_name = dir.rsplit('/').next().unwrap_or("").to_owned();
                    let clear_base = go_folders.iter().filter(|f| f.rsplit('/').next().unwrap_or("") == base_name.as_str()).count() == 1;
                    for (upath, uside) in &word_files {
                        if folder(upath) == dir.as_str() && uside.package == old.package {
                            continue;
                        }
                        if files::generated(&uside.source) {
                            continue;
                        }
                        let ufile = upath.rsplit('/').next().unwrap_or(upath);
                        if ufile.starts_with('_') || ufile.starts_with('.') {
                            continue;
                        }
                        let imports = go_imports(uside);
                        if imports.iter().any(|r| r.alias.as_deref() == Some("*")) {
                            continue;
                        }
                        let u_build = go_build(upath, &uside.source);
                        if f_build.is_some() || u_build.is_some() {
                            let other = go_other_declared(base_files, &change.path, &old.package, name);
                            if go_tagged(&f_build, &u_build, other) {
                                continue;
                            }
                        }
                        let utop = go_top(uside);
                        let sets = go_bound(uside);
                        for rec in &imports {
                            let qual = match &rec.alias {
                                Some(a) if a.as_str() == "*" || a.as_str() == "_" => continue,
                                Some(a) => a.clone(),
                                None => old.package.clone(),
                            };
                            if utop.contains_key(&qual) {
                                continue;
                            }
                            let segs = cut(&rec.path);
                            let hits = match &target_segs {
                                Some(ts) => segs == *ts,
                                None => {
                                    let suffix = !dir_segs.is_empty() && segs.len() >= dir_segs.len() && segs[segs.len() - dir_segs.len()..] == dir_segs[..];
                                    let base_hit = clear_base && segs.last().is_some_and(|l| *l == base_name);
                                    suffix || base_hit
                                }
                            };
                            if !hits {
                                continue;
                            }
                            for (uline, use_id) in go_qualified(uside, &qual, name) {
                                if go_bound_at(uside, &sets, &qual, use_id) {
                                    continue;
                                }
                                out.push(Lost { path: upath.clone(), line: uline, name: format!("{qual}.{name}"), was: was.clone(), declared_file: Some(change.path.clone()), declared_line: Some(*line) });
                            }
                        }
                    }
                }
            }
        }
    }
    // A module object whose member a change took out: `flair.flairOf(...)`.
    {
        struct ModGone {
            target: String,
            name: String,
            was: String,
            declared_line: u32,
            lang: Lang,
        }
        let mut mod_gone: Vec<ModGone> = Vec::new();
        for change in &changes {
            let Some(old_text) = &change.old_text else { continue };
            let Some(old_side) = &change.old else { continue };
            let Some(now_side) = &change.now else { continue };
            if old_side.broken || now_side.broken {
                continue;
            }
            let lang = now_side.lang;
            if lang.family() == Lang::TypeScript {
                let (Some(base_gives), Some(now_gives)) = (js_gives(old_text), js_gives(&now_side.source)) else { continue };
                for name in base_gives.difference(&now_gives) {
                    let line = js_give_line(old_text, name);
                    mod_gone.push(ModGone { target: change.path.clone(), name: name.clone(), was: format!("declared in {}:{line}", change.path), declared_line: line, lang });
                }
            } else if lang == Lang::Python {
                let (Some(base_gives), Some(now_gives)) = (py_namespace(root, base, &change.path, true), py_namespace(root, base, &change.path, false)) else { continue };
                for name in base_gives.difference(&now_gives) {
                    let line = old_side
                        .top
                        .get(name)
                        .copied()
                        .or_else(|| old_side.binds.iter().find(|b| b.scope == 0 && &b.name == name).map(|b| old_side.line(b.pos)))
                        .unwrap_or(1);
                    mod_gone.push(ModGone { target: change.path.clone(), name: name.clone(), was: format!("declared in {}:{line}", change.path), declared_line: line, lang });
                }
            }
        }
        if !mod_gone.is_empty() {
            let lost_words: HashSet<String> = mod_gone.iter().map(|g| g.name.clone()).collect();
            let cand_paths: Vec<&String> = names
                .iter()
                .filter(|p| {
                    let end = p.rsplit('.').next().unwrap_or("");
                    matches!(end, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "py" | "pyi") && !files::vendored(p)
                })
                .collect();
            let scanned: Vec<(Option<Side>, bool)> = sci_engine::parallel(&cand_paths, |path| {
                let path = *path;
                let Ok(src) = files::text(&root.join(path)) else { return (None, false) };
                if !text::words(&src).any(|(_, w)| lost_words.contains(w)) {
                    return (None, false);
                }
                match side(path, &src) {
                    Some(found) if !found.broken => (Some(found), false),
                    _ => (None, true),
                }
            });
            if !scanned.iter().any(|(_, blind)| *blind) {
                let sides: Vec<Side> = scanned.into_iter().filter_map(|(found, _)| found).collect();
                let mut mock_sets: HashSet<(String, String)> = HashSet::new();
                for found in &sides {
                    for id in 0..found.tree.nodes.len() as NodeId {
                        if !matches!(found.tree.node(id).kind, Kind::Let | Kind::Assign) {
                            continue;
                        }
                        for target in found.tree.with_role(id, Role::Target) {
                            if found.tree.node(target).kind != Kind::Member {
                                continue;
                            }
                            let Some(object) = found.tree.child(target, Role::Object) else { continue };
                            if found.tree.node(object).kind == Kind::Name {
                                mock_sets.insert((member_word(found.lang, found.tree.name(object)), member_word(found.lang, found.tree.name(target))));
                            }
                        }
                    }
                }
                let mut commonjs: HashMap<String, bool> = HashMap::new();
                for found in &sides {
                    let js = found.lang.family() == Lang::TypeScript;
                    if !js && found.lang != Lang::Python {
                        continue;
                    }
                    let js_binds: Vec<(String, String, bool)> = if js { js_bindings(found) } else { Vec::new() };
                    let py_binds: Vec<PyBind> = if js { Vec::new() } else { py_bindings(&found.source) };
                    if js_binds.is_empty() && py_binds.is_empty() {
                        continue;
                    }
                    for id in 0..found.tree.nodes.len() as NodeId {
                        let node = found.tree.node(id);
                        if node.kind != Kind::Member || matches!(node.role, Role::Target | Role::Type) {
                            continue;
                        }
                        if node.is(flag::OPTIONAL) {
                            continue;
                        }
                        let parent = found.parents.get(id as usize).copied().unwrap_or(u32::MAX);
                        if parent != u32::MAX && found.tree.node(parent).is(flag::OPTIONAL) {
                            continue;
                        }
                        if above(&found.tree, &found.parents, id, |k| matches!(k, Kind::Import | Kind::ScopeDecl | Kind::Label), |r| matches!(r, Role::Target | Role::Pattern)) {
                            continue;
                        }
                        if guarded_member(found, id) {
                            continue;
                        }
                        let member = member_word(found.lang, found.tree.name(id));
                        if member.is_empty() || member == "_" || member.starts_with("__") {
                            continue;
                        }
                        let Some(object) = found.tree.child(id, Role::Object) else { continue };
                        let full = found.source.get(found.tree.node(object).start as usize..node.end as usize).unwrap_or("");
                        let Some(cut) = full.rfind(['.', ':']) else { continue };
                        let chain = &full[..cut];
                        if mock_sets.contains(&(chain.split('.').next().unwrap_or("").to_owned(), member.clone())) {
                            continue;
                        }
                        let target: Option<String> = if js {
                            js_binds.iter().filter(|b| b.0.as_str() == chain).find_map(|b| {
                                let resolved = script_file(&found.path, &b.1, &names_set)?;
                                if b.2 {
                                    let known = commonjs.entry(resolved.clone()).or_insert_with(|| {
                                        let text = files::at(root, base, &resolved)
                                            .ok()
                                            .flatten()
                                            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                                            .or_else(|| files::text(&root.join(&resolved)).ok());
                                        text.is_some_and(|src| js_commonjs_object(&src))
                                    });
                                    if !*known {
                                        return None;
                                    }
                                }
                                Some(resolved)
                            })
                        } else {
                            let segs: Vec<&str> = chain.split('.').collect();
                            py_binds.iter().filter(|b| b.bound.as_str() == segs[0]).find_map(|b| {
                                let module = if b.aliased {
                                    let mut parts: Vec<&str> = b.module.split('.').collect();
                                    parts.extend(segs[1..].iter().copied());
                                    parts.join(".")
                                } else {
                                    let want: Vec<&str> = b.module.split('.').collect();
                                    if segs.len() < want.len() || segs[..want.len()] != want[..] {
                                        return None;
                                    }
                                    chain.to_owned()
                                };
                                python_file(&found.path, &module, &names_set)
                            })
                        };
                        let Some(target) = target else { continue };
                        if js && js_reassigned(found, chain) {
                            continue;
                        }
                        if !js && found.binds.iter().filter(|b| b.name == chain.split('.').next().unwrap_or("")).map(|b| b.pos).collect::<HashSet<u32>>().len() > 1 {
                            continue;
                        }
                        for gone in &mod_gone {
                            if gone.target == target && gone.name == member && gone.lang.family() == found.lang.family() {
                                out.push(Lost {
                                    path: found.path.clone(),
                                    line: found.line(node.start),
                                    name: full.to_owned(),
                                    was: gone.was.clone(),
                                    declared_file: Some(gone.target.clone()),
                                    declared_line: Some(gone.declared_line),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    out.extend(sk_out);
    out.extend(ut4);
    out.extend(php_types);
    out.extend(php_uses);
    out.extend(unexported);
    out.sort_by(|a, b| (a.path.as_str(), a.line, a.name.as_str()).cmp(&(b.path.as_str(), b.line, b.name.as_str())));
    let mut seen: HashSet<(String, u32, String)> = HashSet::new();
    out.retain(|lost_place| seen.insert((lost_place.path.clone(), lost_place.line, lost_place.name.clone())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn write(root: &Path, path: &str, text: &str) {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn git(root: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(root).args(args).status().unwrap().success());
    }

    fn project(base: &[(&str, &str)], now: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in base {
            write(dir.path(), path, text);
        }
        git(dir.path(), &["init", "-q"]);
        git(dir.path(), &["add", "-A"]);
        git(dir.path(), &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "one"]);
        for (path, text) in now {
            write(dir.path(), path, text);
        }
        dir
    }

    fn find(dir: &tempfile::TempDir, changed: &[&str]) -> Vec<(String, u32, String, String)> {
        find_at(dir, "HEAD", changed)
    }

    fn find_at(dir: &tempfile::TempDir, base: &str, changed: &[&str]) -> Vec<(String, u32, String, String)> {
        let changed: Vec<String> = changed.iter().map(|s| (*s).to_owned()).collect();
        lost(dir.path(), base, &changed).into_iter().map(|l| (l.path, l.line, l.name, l.was)).collect()
    }

    fn commit_all(dir: &tempfile::TempDir) {
        git(dir.path(), &["add", "-A"]);
        git(dir.path(), &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "next"]);
    }

    #[test]
    fn a_name_moved_in_rust_is_lost_until_it_is_imported() {
        let base = [
            ("src/session/cli.rs", "pub fn page() -> u8 { 1 }\nfn show() -> u8 { page() }\n"),
            ("src/memory/format.rs", "pub fn other() -> u8 { 2 }\n"),
        ];
        let dir = project(
            &base,
            &[
                ("src/session/cli.rs", "fn show() -> u8 { page() }\n"),
                ("src/memory/format.rs", "pub fn other() -> u8 { 2 }\npub fn page() -> u8 { 1 }\n"),
            ],
        );
        assert_eq!(
            find(&dir, &["src/session/cli.rs", "src/memory/format.rs"]),
            [("src/session/cli.rs".to_owned(), 1, "page".to_owned(), "declared here; now in src/memory/format.rs:2".to_owned())]
        );
        // Its tests open the file itself: the name is lost all the same.
        let tested = "fn show() -> u8 { run(page) }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn shows() { show(); }\n}\n";
        let dir = project(&base, &[("src/session/cli.rs", tested), ("src/memory/format.rs", "pub fn page() -> u8 { 1 }\n")]);
        assert_eq!(find(&dir, &["src/session/cli.rs", "src/memory/format.rs"]).len(), 1);
        let dir = project(
            &base,
            &[
                ("src/session/cli.rs", "use crate::memory::format::page;\nfn show() -> u8 { page() }\n"),
                ("src/memory/format.rs", "pub fn other() -> u8 { 2 }\npub fn page() -> u8 { 1 }\n"),
            ],
        );
        assert!(find(&dir, &["src/session/cli.rs", "src/memory/format.rs"]).is_empty());
        // Who imported it from the file that lost it, by a crate path.
        let dir = project(
            &[("src/memory/format.rs", "pub fn page() -> u8 { 1 }\n"), ("src/session/cli.rs", "use crate::memory::format::page;\nfn show() -> u8 { page() }\n")],
            &[("src/memory/format.rs", "pub fn other() -> u8 { 2 }\n")],
        );
        assert_eq!(
            find(&dir, &["src/memory/format.rs"]),
            [("src/session/cli.rs".to_owned(), 1, "page".to_owned(), "declared in src/memory/format.rs:1".to_owned())]
        );
    }

    #[test]
    fn a_name_renamed_is_told_once_with_where_it_was_declared() {
        let now = "function formatSizeRenamed(bytes) {\n  return `${bytes} B`;\n}\nconsole.log(formatSize(1));\nconsole.log(formatSize(2));\n";
        let dir = project(
            &[("a.js", &now.replace("formatSizeRenamed", "formatSize"))],
            &[("a.js", now)],
        );
        let changed: Vec<String> = ["a.js".to_owned()].to_vec();
        let list = lost(dir.path(), "HEAD", &changed);
        assert_eq!(list.len(), 2, "{list:?}");
        assert!(list.iter().all(|l| l.declared_file.as_deref() == Some("a.js") && l.declared_line == Some(1)), "{list:?}");
        assert_eq!(block(&list), "1 name is used and nothing declares it any more:\nformatSize  declared until now at a.js:1  still used at a.js:4, a.js:5");
    }

    #[test]
    fn typescript_imported_by_the_name_of_its_script_is_found() {
        let util = "export function helper(x: string): number {\n  return x.length;\n}\nexport const other = 1;\n";
        let one = "import { helper } from './util.js';\nexport const a = helper('x');\n";
        let dir = project(&[("src/util.ts", util), ("src/one.ts", one)], &[("src/util.ts", "export const other = 1;\n")]);
        let list = lost(dir.path(), "HEAD", &["src/util.ts".to_owned()]);
        assert!(list.iter().any(|l| l.path == "src/one.ts" && l.name == "helper" && l.declared_file.as_deref() == Some("src/util.ts")), "{list:?}");
        // Still given: nothing is lost.
        let dir = project(&[("src/util.ts", util), ("src/one.ts", one)], &[("src/util.ts", &util.replace("x.length", "x.length + 1"))]);
        assert!(lost(dir.path(), "HEAD", &["src/util.ts".to_owned()]).is_empty());
    }

    #[test]
    fn a_name_each_file_declared_is_two_names() {
        let a_now = "def helper2(x):\n    return x + 1\n\n\ndef via(x):\n    a = helper(x)\n    b = helper(x)\n    c = helper(x)\n    d = helper(x)\n    e = helper(x)\n    f = helper(x)\n    g = helper(x)\n    return a + b + c + d + e + f + g\n";
        let b_now = "# b\n# b\ndef helper2(x):\n    return x + 2\n\n\ndef use_b(x):\n    return helper(x)\n";
        let dir = project(
            &[("a.py", &a_now.replace("helper2", "helper")), ("b.py", &b_now.replace("helper2", "helper"))],
            &[("a.py", a_now), ("b.py", b_now)],
        );
        let changed: Vec<String> = vec!["a.py".to_owned(), "b.py".to_owned()];
        let list = lost(dir.path(), "HEAD", &changed);
        assert_eq!(list.len(), 8, "{list:?}");
        assert_eq!(
            block(&list),
            "2 names are used and nothing declares them any more:\nhelper  declared until now at a.py:1  still used at a.py:6, a.py:7, a.py:8, a.py:9, a.py:10 and 2 more\nhelper  declared until now at b.py:3  still used at b.py:8"
        );
    }

    #[test]
    fn a_name_moved_in_python_is_lost_until_it_is_imported_or_bound() {
        let base = [
            ("app.py", "def page():\n    return 1\n\n\ndef show():\n    return page()\n"),
            ("helpers.py", "def other():\n    return 2\n"),
        ];
        let dir = project(
            &base,
            &[("app.py", "def show():\n    return page()\n"), ("helpers.py", "def other():\n    return 2\n\n\ndef page():\n    return 1\n")],
        );
        assert_eq!(find(&dir, &["app.py", "helpers.py"]), [("app.py".to_owned(), 2, "page".to_owned(), "declared here; now in helpers.py:5".to_owned())]);
        let dir = project(
            &base,
            &[("app.py", "from helpers import page\n\n\ndef show():\n    return page()\n"), ("helpers.py", "def other():\n    return 2\n\n\ndef page():\n    return 1\n")],
        );
        assert!(find(&dir, &["app.py", "helpers.py"]).is_empty());
        let dir = project(&base, &[("app.py", "def show(page):\n    return page()\n")]);
        assert!(find(&dir, &["app.py"]).is_empty());
        let dir = project(&base, &[("app.py", "def show(:\n    return page()\n")]);
        assert!(find(&dir, &["app.py"]).is_empty(), "a file not read whole is skipped");
        // Another file still imports it from the file that lost it.
        let dir = project(
            &[("a.py", "def page():\n    return 1\n"), ("b.py", "def page():\n    return 1\n"), ("main.py", "from a import page\n\nprint(page())\n")],
            &[("a.py", "def other():\n    return 1\n")],
        );
        assert_eq!(find(&dir, &["a.py"]), [("main.py".to_owned(), 1, "page".to_owned(), "declared in a.py:1; now in b.py:1".to_owned())]);
        let dir = project(
            &[("a.py", "def page():\n    return 1\n"), ("b.py", "def page():\n    return 1\n"), ("main.py", "from a import page\n\nprint(page())\n")],
            &[("a.py", "from b import page\n")],
        );
        assert!(find(&dir, &["a.py"]).is_empty(), "offered again by an import");
    }

    #[test]
    fn python_match_patterns_bind_their_names() {
        let now = "class Point:\n    pass\n\ndef parse(obj):\n    match obj:\n        case {\"kind\": \"pt\", \"x\": px, \"y\": py} as whole:\n            return px, py, whole\n        case {\"a\": 1, **extra}:\n            return extra\n        case (1, val) | (2, val):\n            return val\n        case [head, *tail]:\n            return head, tail\n        case Point(x=cx, y=cy):\n            return cx, cy\n        case Point(px2, py2):\n            return px2, py2\n        case ((1, v) as pair):\n            return v, pair\n        case UPPER:\n            return UPPER\n        case _:\n            return None\n";
        let dir = project(&[("patterns.py", "x = 0\n")], &[("patterns.py", now)]);
        assert!(find(&dir, &["patterns.py"]).is_empty(), "{:?}", find(&dir, &["patterns.py"]));
        // A name no pattern bound is still told.
        let dir = project(&[("patterns.py", "x = 0\n")], &[("patterns.py", &now.replace("return px, py, whole", "return px, py, whole, missing"))]);
        assert_eq!(find(&dir, &["patterns.py"]), [("patterns.py".to_owned(), 7, "missing".to_owned(), "declared nowhere".to_owned())]);
        // A dotted name binds nothing: the name it reads is a use.
        let dotted = "def parse(obj):\n    match obj:\n        case Color.RED:\n            return Color\n        case _:\n            return None\n";
        let dir = project(&[("patterns.py", "x = 0\n")], &[("patterns.py", dotted)]);
        assert_eq!(find(&dir, &["patterns.py"]), [("patterns.py".to_owned(), 4, "Color".to_owned(), "declared nowhere".to_owned())]);
    }

    #[test]
    fn a_python_type_alias_binds_its_name_where_it_stands() {
        let now = "def make():\n    type Pair = tuple[int, int]\n    return Pair\n";
        let dir = project(&[("alias.py", "x = 0\n")], &[("alias.py", now)]);
        assert!(find(&dir, &["alias.py"]).is_empty(), "{:?}", find(&dir, &["alias.py"]));
        let module = "type Pair = int\n\ndef make():\n    return Pair\n";
        let dir = project(&[("alias.py", "x = 0\n")], &[("alias.py", module)]);
        assert!(find(&dir, &["alias.py"]).is_empty(), "{:?}", find(&dir, &["alias.py"]));
        // The type parameters bind inside the alias only.
        let leak = "type Pair[T] = tuple[T, T]\n\ndef make():\n    return T\n";
        let dir = project(&[("alias.py", "x = 0\n")], &[("alias.py", leak)]);
        assert_eq!(find(&dir, &["alias.py"]), [("alias.py".to_owned(), 4, "T".to_owned(), "declared nowhere".to_owned())]);
        // Outside the function it stands in, the name is lost all the same.
        let outside = "def make():\n    type Pair = tuple[int, int]\n    return Pair\n\ndef other():\n    return Pair\n";
        let dir = project(&[("alias.py", "x = 0\n")], &[("alias.py", outside)]);
        assert_eq!(find(&dir, &["alias.py"]), [("alias.py".to_owned(), 6, "Pair".to_owned(), "declared nowhere".to_owned())]);
    }

    #[test]
    fn now_in_only_from_a_file_the_user_could_import() {
        // A JavaScript script's const is no `now in` for a Rust use.
        let dir = project(
            &[
                ("src/support.rs", "pub fn root() -> &'static str { \".\" }\npub fn path() -> &'static str { root() }\n"),
                ("scripts/stage.mjs", "const root = \"/tmp\";\nconsole.log(root);\n"),
            ],
            &[("src/support.rs", "pub fn repo_root() -> &'static str { \".\" }\npub fn path() -> &'static str { root() }\n")],
        );
        assert_eq!(find(&dir, &["src/support.rs"]), [("src/support.rs".to_owned(), 2, "root".to_owned(), "declared here".to_owned())]);
        // Moved to a `pub` function of the same language: `now in` there.
        let dir = project(
            &[("src/support.rs", "pub fn root() -> &'static str { \".\" }\npub fn path() -> &'static str { root() }\n")],
            &[
                ("src/support.rs", "pub fn path() -> &'static str { root() }\n"),
                ("src/other.rs", "pub fn root() -> &'static str { \".\" }\n"),
            ],
        );
        assert_eq!(
            find(&dir, &["src/support.rs", "src/other.rs"]),
            [("src/support.rs".to_owned(), 1, "root".to_owned(), "declared here; now in src/other.rs:1".to_owned())]
        );
        // An unexported const of a test is no `now in` for an importer.
        let base = [
            ("package.json", "{\"name\":\"f7\",\"type\":\"module\"}\n"),
            ("shared.js", "export function fmt(rows) {\n  return rows.join(\"|\");\n}\n"),
            ("app.js", "import { fmt } from \"./shared.js\";\nconsole.log(fmt([\"a\"]));\n"),
            ("unrelated.test.js", "const fmt = (x = 1) => \"fixture-\" + x;\nconsole.log(fmt());\n"),
        ];
        let dir = project(&base, &[("shared.js", "export function formatRow(rows) {\n  return rows.join(\"|\");\n}\n")]);
        assert_eq!(find(&dir, &["shared.js"]), [("app.js".to_owned(), 1, "fmt".to_owned(), "declared in shared.js:1".to_owned())]);
        // Exported there, it is where the name now is.
        let mut exported = base;
        exported[3].1 = "export const fmt = (x = 1) => \"fixture-\" + x;\nconsole.log(fmt());\n";
        let dir = project(&exported, &[("shared.js", "export function formatRow(rows) {\n  return rows.join(\"|\");\n}\n")]);
        assert_eq!(
            find(&dir, &["shared.js"]),
            [("app.js".to_owned(), 1, "fmt".to_owned(), "declared in shared.js:1; now in unrelated.test.js:1".to_owned())]
        );
    }

    #[test]
    fn a_shorthand_in_typescript_is_a_use_but_a_key_is_not() {
        let dir = project(
            &[("a.ts", "export function page() { return 1; }\nexport function show() { return { page }; }\n"), ("b.ts", "export function other() { return 2; }\n")],
            &[("a.ts", "export function show() { return { page }; }\n"), ("b.ts", "export function other() { return 2; }\nexport function page() { return 1; }\n")],
        );
        assert_eq!(find(&dir, &["a.ts", "b.ts"]), [("a.ts".to_owned(), 1, "page".to_owned(), "declared here; now in b.ts:2".to_owned())]);
        let dir = project(
            &[("a.ts", "export function page() { return 1; }\nexport function show() { return { page }; }\n")],
            &[("a.ts", "export function show() { return { page: 1 }; }\n")],
        );
        assert!(find(&dir, &["a.ts"]).is_empty());
        // A type used only as a type is a use.
        let dir = project(
            &[("a.ts", "export type Page = { x: number };\nexport function show(p: Page) { return p.x; }\n")],
            &[("a.ts", "export function show(p: Page) { return p.x; }\n")],
        );
        assert_eq!(find(&dir, &["a.ts"]), [("a.ts".to_owned(), 1, "Page".to_owned(), "declared here".to_owned())]);
        // Another file still imports it by name from the file that lost it.
        let dir = project(
            &[("a.ts", "export function page() { return 1; }\n"), ("b.ts", "export function page() { return 1; }\n"), ("main.ts", "import { page } from './a';\nconsole.log(page());\n")],
            &[("a.ts", "export function other() { return 1; }\n")],
        );
        assert_eq!(find(&dir, &["a.ts"]), [("main.ts".to_owned(), 1, "page".to_owned(), "declared in a.ts:1; now in b.ts:1".to_owned())]);
        let dir = project(
            &[("a.ts", "export function page() { return 1; }\n"), ("b.ts", "export function page() { return 1; }\n"), ("main.ts", "import { page } from './a';\nconsole.log(page());\n")],
            &[("a.ts", "export { page } from './b';\n")],
        );
        assert!(find(&dir, &["a.ts"]).is_empty(), "offered again there");
    }

    #[test]
    fn a_name_in_go_is_lost_only_from_another_folder() {
        let a = "package p\n\nfunc page() int { return 1 }\n\nfunc Show() int { return page() }\n";
        let dir = project(
            &[("pkg/a.go", a), ("pkg/b.go", "package p\n")],
            &[("pkg/a.go", "package p\n\nfunc Show() int { return page() }\n"), ("pkg/b.go", "package p\n\nfunc page() int { return 1 }\n")],
        );
        assert!(find(&dir, &["pkg/a.go", "pkg/b.go"]).is_empty());
        let dir = project(
            &[("pkg/a.go", a), ("other/c.go", "package p\n")],
            &[("pkg/a.go", "package p\n\nfunc Show() int { return page() }\n"), ("other/c.go", "package p\n\nfunc page() int { return 1 }\n")],
        );
        // `page` is not exported: another folder's package cannot import it.
        assert_eq!(find(&dir, &["pkg/a.go", "other/c.go"]), [("pkg/a.go".to_owned(), 3, "page".to_owned(), "declared here".to_owned())]);
    }

    #[test]
    fn a_go_name_used_from_another_file_of_the_package_is_told() {
        let a = "package mini\n\nfunc EscapeSeg(s string) string {\n\treturn s + \"!\"\n}\n\nfunc Keep() string {\n\treturn \"keep\"\n}\n";
        let b = "package mini\n\nfunc UseIt(s string) string {\n\treturn EscapeSeg(s)\n}\n";
        let gone = "package mini\n\nfunc Keep() string {\n\treturn \"keep\"\n}\n";
        let dir = project(&[("a.go", a), ("b.go", b)], &[("a.go", gone)]);
        assert_eq!(find(&dir, &["a.go"]), [("b.go".to_owned(), 4, "EscapeSeg".to_owned(), "declared in a.go:3".to_owned())]);
        // Renamed: the same telling, at the old name.
        let renamed = gone.replace("func Keep", "func EscapeSeg2(s string) string { return s }\n\nfunc Keep");
        let dir = project(&[("a.go", a), ("b.go", b)], &[("a.go", &renamed)]);
        assert_eq!(find(&dir, &["a.go"]), [("b.go".to_owned(), 4, "EscapeSeg".to_owned(), "declared in a.go:3".to_owned())]);
        // A type, from its package as a type, under an alias.
        let util = "package util\n\ntype Page struct{ X int }\n\nfunc Keep() int { return 1 }\n";
        let main = "package main\n\nimport u \"example.com/mini/util\"\n\nfunc main() { _ = u.Page{X: 1} }\n";
        let base = [("go.mod", "module example.com/mini\n\ngo 1.22\n"), ("util/util.go", util), ("main.go", main)];
        let dir = project(&base, &[("util/util.go", "package util\n\nfunc Keep() int { return 1 }\n")]);
        assert_eq!(find(&dir, &["util/util.go"]), [("main.go".to_owned(), 5, "u.Page".to_owned(), "declared in util/util.go:3".to_owned())]);
        let dir = project(&base, &[("util/util.go", util)]);
        assert!(find(&dir, &["util/util.go"]).is_empty());
        // A constant of a block, with iota, and a variable of a block.
        let dir = project(
            &[("a.go", "package mini\n\nconst (\n\tOne = iota\n\tTwo\n)\n\nfunc Keep() int { return 1 }\n"), ("b.go", "package mini\n\nfunc Use() int { return Two }\n")],
            &[("a.go", "package mini\n\nfunc Keep() int { return 1 }\n")],
        );
        assert_eq!(find(&dir, &["a.go"]), [("b.go".to_owned(), 3, "Two".to_owned(), "declared in a.go:5".to_owned())]);
        let dir = project(
            &[("a.go", "package mini\n\nvar (\n\tAlpha = 1\n\tBeta = 2\n)\n"), ("b.go", "package mini\n\nfunc Use() int { return Beta }\n")],
            &[("a.go", "package mini\n")],
        );
        assert_eq!(find(&dir, &["a.go"]), [("b.go".to_owned(), 3, "Beta".to_owned(), "declared in a.go:5".to_owned())]);
        // Moved to another folder: told, with where it is now.
        let util = "package util\n\nfunc Beta(x int) int { return x * 2 }\n\nfunc Keep() int { return 1 }\n";
        let main = "package main\n\nimport \"example.com/mini/util\"\n\nfunc main() { _ = util.Beta(3) }\n";
        let dir = project(
            &[("go.mod", "module example.com/mini\n\ngo 1.22\n"), ("util/util.go", util), ("main.go", main)],
            &[("util/util.go", "package util\n\nfunc Keep() int { return 1 }\n"), ("other/util.go", util)],
        );
        assert_eq!(find(&dir, &["util/util.go", "other/util.go"]), [("main.go".to_owned(), 5, "util.Beta".to_owned(), "declared in util/util.go:3; now in other/util.go:3".to_owned())]);
        // Tagged on one side only, with no other declarer at the base: told.
        let dir = project(
            &[("a_linux.go", "package mini\n\nfunc helper() int { return 1 }\n"), ("b.go", "package mini\n\nfunc Use() int { return helper() }\n")],
            &[("a_linux.go", "package mini\n")],
        );
        assert_eq!(find(&dir, &["a_linux.go"]), [("b.go".to_owned(), 3, "helper".to_owned(), "declared in a_linux.go:3".to_owned())]);
        // A method of the name does not declare it bare.
        let dir = project(
            &[("a.go", "package mini\n\nfunc Helper() int { return 1 }\n"), ("b.go", "package mini\n\ntype T struct{}\n\nfunc (T) Helper() int { return 2 }\n\nfunc Use() int { return Helper() }\n")],
            &[("a.go", "package mini\n")],
        );
        assert_eq!(find(&dir, &["a.go"]), [("b.go".to_owned(), 7, "Helper".to_owned(), "declared in a.go:3".to_owned())]);
        // An exported name, from a test package through its import.
        let dir = project(
            &[("go.mod", "module example.com/mini\n\ngo 1.22\n"), ("a.go", "package mini\n\nfunc Beta() int { return 1 }\n"), ("a_test.go", "package mini_test\n\nimport \"example.com/mini\"\n\nfunc TestUse() { _ = mini.Beta() }\n")],
            &[("a.go", "package mini\n")],
        );
        assert_eq!(find(&dir, &["a.go"]), [("a_test.go".to_owned(), 5, "mini.Beta".to_owned(), "declared in a.go:3".to_owned())]);
    }

    #[test]
    fn a_go_name_declared_shadowed_tagged_or_generated_elsewhere_is_not_told() {
        let a = "package mini\n\nfunc helper() int { return 1 }\n";
        let b = "package mini\n\nfunc Use() int { return helper() }\n";
        // Declared again in the folder: nothing is lost.
        let dir = project(&[("a.go", a), ("b.go", b)], &[("a.go", "package mini\n"), ("b.go", "package mini\n\nfunc helper() int { return 1 }\n\nfunc Use() int { return helper() }\n")]);
        assert!(find(&dir, &["a.go", "b.go"]).is_empty());
        // A parameter binds in its function only; the use in the other function is told.
        let dir = project(&[("a.go", a), ("b.go", "package mini\n\nfunc A(helper int) int { return helper }\n\nfunc B() int { return helper() }\n")], &[("a.go", "package mini\n")]);
        assert_eq!(find(&dir, &["a.go"]), [("b.go".to_owned(), 5, "helper".to_owned(), "declared in a.go:3".to_owned())]);
        // A field key is not a use.
        let dir = project(
            &[("a.go", "package mini\n\nfunc Helper() int { return 1 }\n"), ("b.go", "package mini\n\ntype S struct{ Helper int }\n\nvar V = S{Helper: 2}\n")],
            &[("a.go", "package mini\n")],
        );
        assert!(find(&dir, &["a.go"]).is_empty());
        // In a test package, an unexported name is another package.
        let dir = project(&[("a.go", a), ("a_test.go", "package mini_test\n\nfunc TestUse() { _ = helper() }\n")], &[("a.go", "package mini\n")]);
        assert!(find(&dir, &["a.go"]).is_empty());
        // No dot import: what a dot import may give is not told.
        let dir = project(
            &[("go.mod", "module example.com/mini\n\ngo 1.22\n"), ("util/util.go", "package util\n\nfunc Beta() int { return 1 }\n"), ("main.go", "package main\n\nimport . \"example.com/mini/util\"\n\nfunc main() { _ = Beta() }\n")],
            &[("util/util.go", "package util\n")],
        );
        assert!(find(&dir, &["util/util.go"]).is_empty());
        // Declared under a build tag in another file at the base: silence.
        let dir = project(
            &[("a_linux.go", a), ("a_windows.go", "package mini\n\nfunc helper() int { return 2 }\n"), ("b.go", b)],
            &[("a_linux.go", "package mini\n"), ("a_windows.go", "package mini\n")],
        );
        assert!(find(&dir, &["a_linux.go", "a_windows.go"]).is_empty());
        // Written by a tool: silence.
        let dir = project(&[("a.go", a), ("b.go", b)], &[("a.go", "package mini\n"), ("b.go", "// Code generated by protoc-gen-go. DO NOT EDIT.\npackage mini\n\nfunc Use() int { return helper() }\n")]);
        assert!(find(&dir, &["a.go", "b.go"]).is_empty());
        // A file of the folder not read whole: silence.
        let dir = project(&[("a.go", a), ("b.go", "package mini\n\nfunc Use() int { return helper( }\n")], &[("a.go", "package mini\n")]);
        assert!(find(&dir, &["a.go"]).is_empty());
        // Kept with the code of others: silence.
        let dir = project(&[("vendor/mini/a.go", a), ("vendor/mini/b.go", b)], &[("vendor/mini/a.go", "package mini\n")]);
        assert!(find(&dir, &["vendor/mini/a.go"]).is_empty());
    }

    #[test]
    fn a_swift_name_used_from_another_file_of_the_module_is_told() {
        let pkg = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"App\", targets: [.target(name: \"App\"), .testTarget(name: \"AppTests\", dependencies: [\"App\"])])\n";
        let a = "import Foundation\n\nfunc helper(_ x: Int) -> Int {\n    return x + 1\n}\n\nfunc keep() -> Int { return 0 }\n";
        let b = "import Foundation\n\nfunc f() -> Int {\n    return helper(2)\n}\n";
        let gone = "import Foundation\n\nfunc keep() -> Int { return 0 }\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", b)], &[("Sources/App/a.swift", gone)]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Sources/App/b.swift".to_owned(), 4, "helper".to_owned(), "declared in Sources/App/a.swift:3".to_owned())]);
        // Renamed: the same telling, at the old name.
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", b)], &[("Sources/App/a.swift", &gone.replace("func keep", "func moved(_ x: Int) -> Int { return x }\n\nfunc keep"))]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Sources/App/b.swift".to_owned(), 4, "helper".to_owned(), "declared in Sources/App/a.swift:3".to_owned())]);
        // A type, used as a type in the other file.
        let types = "import Foundation\n\nstruct CardView {\n    var title = 1\n}\n\nfunc keep() -> Int { return 0 }\n";
        let uses = "import Foundation\n\nfunc f() -> Int {\n    let view = CardView()\n    return view.title\n}\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", types), ("Sources/App/b.swift", uses)], &[("Sources/App/a.swift", gone)]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Sources/App/b.swift".to_owned(), 4, "CardView".to_owned(), "declared in Sources/App/a.swift:3".to_owned())]);
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", types), ("Sources/App/b.swift", uses)], &[("Sources/App/a.swift", types)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // A constant of the module, used bare in the other file.
        let values = "import Foundation\n\nlet topLimit = 10\n\nfunc keep() -> Int { return 0 }\n";
        let reads = "import Foundation\n\nfunc f() -> Int {\n    return topLimit\n}\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", values), ("Sources/App/b.swift", reads)], &[("Sources/App/a.swift", gone)]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Sources/App/b.swift".to_owned(), 4, "topLimit".to_owned(), "declared in Sources/App/a.swift:3".to_owned())]);
        // A test file that imports the module sees its names.
        let test = "@testable import App\n\nfunc testIt() -> Int {\n    return helper(2)\n}\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Tests/AppTests/t.swift", test)], &[("Sources/App/a.swift", gone)]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Tests/AppTests/t.swift".to_owned(), 4, "helper".to_owned(), "declared in Sources/App/a.swift:3".to_owned())]);
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Tests/AppTests/t.swift", "func testIt() -> Int {\n    return helper(2)\n}\n")], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty(), "a test file that does not import the module");
    }

    #[test]
    fn a_swift_static_member_used_from_another_file_is_told() {
        let pkg = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"App\", targets: [.target(name: \"App\")])\n";
        let ty = "struct GestureOverlayGeometry {\n    static let limit = 3\n}\n";
        let ext = "extension GestureOverlayGeometry {\n    static func applyHotspotOffset(_ x: Int) -> Int { return x }\n    static func keep(_ x: Int) -> Int { return x }\n}\n";
        let use_it = "func f() -> Int {\n    return GestureOverlayGeometry.applyHotspotOffset(2)\n}\n";
        let gone = "extension GestureOverlayGeometry {\n    static func keep(_ x: Int) -> Int { return x }\n}\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/t.swift", ty), ("Sources/App/e.swift", ext), ("Sources/App/b.swift", use_it)], &[("Sources/App/e.swift", gone)]);
        assert_eq!(find(&dir, &["Sources/App/e.swift"]), [("Sources/App/b.swift".to_owned(), 2, "GestureOverlayGeometry.applyHotspotOffset".to_owned(), "declared in Sources/App/e.swift:2".to_owned())]);
        let dir = project(&[("Package.swift", pkg), ("Sources/App/t.swift", ty), ("Sources/App/e.swift", ext), ("Sources/App/b.swift", use_it)], &[("Sources/App/e.swift", ext)]);
        assert!(find(&dir, &["Sources/App/e.swift"]).is_empty());
        // Still given by an extension in another file: nothing is lost.
        let dir = project(&[("Package.swift", pkg), ("Sources/App/t.swift", ty), ("Sources/App/e.swift", ext), ("Sources/App/f.swift", ext), ("Sources/App/b.swift", use_it)], &[("Sources/App/e.swift", gone)]);
        assert!(find(&dir, &["Sources/App/e.swift"]).is_empty());
        // In the type itself, in its own file: told as before.
        let own = "struct GestureOverlayGeometry {\n    static func applyHotspotOffset(_ x: Int) -> Int { return x }\n}\n\nfunc f() -> Int { return GestureOverlayGeometry.applyHotspotOffset(2) }\n";
        let own_gone = "struct GestureOverlayGeometry {\n}\n\nfunc f() -> Int { return GestureOverlayGeometry.applyHotspotOffset(2) }\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", own)], &[("Sources/App/a.swift", own_gone)]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Sources/App/a.swift".to_owned(), 4, "GestureOverlayGeometry.applyHotspotOffset".to_owned(), "declared in Sources/App/a.swift:2".to_owned())]);
    }

    #[test]
    fn a_swift_name_declared_elsewhere_shadowed_or_guarded_is_not_told() {
        let pkg = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"App\", targets: [.target(name: \"App\")])\n";
        let a = "func helper(_ x: Int) -> Int { return x }\n";
        let gone = "func keep() -> Int { return 0 }\n";
        // Declared again in the module: nothing is lost.
        let dir = project(
            &[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", "func f() -> Int { return helper(2) }\n")],
            &[("Sources/App/a.swift", gone), ("Sources/App/b.swift", "func helper(_ x: Int) -> Int { return x }\n\nfunc f() -> Int { return helper(2) }\n")],
        );
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // A parameter binds in its function only; the use in the other function is told.
        let shadowed = "func g(helper: Int) -> Int { return helper }\n\nfunc f() -> Int { return helper(2) }\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", shadowed)], &[("Sources/App/a.swift", gone)]);
        assert_eq!(find(&dir, &["Sources/App/a.swift"]), [("Sources/App/b.swift".to_owned(), 3, "helper".to_owned(), "declared in Sources/App/a.swift:1".to_owned())]);
        // Bound in the function that uses it: silence.
        let bound = "func f(helper: Int) -> Int { return helper }\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", bound)], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // In another module, with no import of this one: silence.
        let other_pkg = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"App\", targets: [.target(name: \"App\"), .target(name: \"Other\")])\n";
        let dir = project(&[("Package.swift", other_pkg), ("Sources/App/a.swift", a), ("Sources/Other/b.swift", "func f() -> Int { return helper(2) }\n")], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // A name of two letters: silence.
        let short = "func go(_ x: Int) -> Int { return x }\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", short), ("Sources/App/b.swift", "func f() -> Int { return go(2) }\n")], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // Inside a `#if` that both texts have: silence.
        let guarded = "#if DEBUG\nfunc f() -> Int { return helper(2) }\n#endif\n";
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", guarded)], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // A file of the module not read whole: silence.
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", "func f() -> Int { return helper( }\n")], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
        // Written by a tool: silence.
        let dir = project(&[("Package.swift", pkg), ("Sources/App/a.swift", a), ("Sources/App/b.swift", "// Code generated by Sourcery. DO NOT EDIT.\nfunc f() -> Int { return helper(2) }\n")], &[("Sources/App/a.swift", gone)]);
        assert!(find(&dir, &["Sources/App/a.swift"]).is_empty());
    }

    #[test]
    fn a_kotlin_name_used_from_another_file_of_the_package_is_told() {
        let a = "package sample.pkg\n\nfun helper(x: Int): Int { return x + 1 }\n\nfun keep(): Int { return 0 }\n";
        let b = "package sample.pkg\n\nfun f(): Int {\n    return helper(2)\n}\n";
        let gone = "package sample.pkg\n\nfun keep(): Int { return 0 }\n";
        let dir = project(&[("pkg/a.kt", a), ("pkg/b.kt", b)], &[("pkg/a.kt", gone)]);
        assert_eq!(find(&dir, &["pkg/a.kt"]), [("pkg/b.kt".to_owned(), 4, "helper".to_owned(), "declared in pkg/a.kt:3".to_owned())]);
        // Renamed: the same telling, at the old name.
        let dir = project(&[("pkg/a.kt", a), ("pkg/b.kt", b)], &[("pkg/a.kt", &gone.replace("fun keep", "fun moved(x: Int): Int { return x }\n\nfun keep"))]);
        assert_eq!(find(&dir, &["pkg/a.kt"]), [("pkg/b.kt".to_owned(), 4, "helper".to_owned(), "declared in pkg/a.kt:3".to_owned())]);
        // A class, an object and a `typealias`, used as types and as a member.
        let types = "package sample.pkg\n\nclass CardView\ndata class Point(val x: Int = 0)\nobject Registry { fun add(x: Int): Int { return x } }\ntypealias Handler = (Int) -> Int\nfun keep(): Int { return 0 }\n";
        let uses = "package sample.pkg\n\nfun f(): Int {\n    val view = CardView()\n    val again: Handler = { it }\n    return Registry.add(view.hashCode()) + Point().x + again(1)\n}\n";
        let dir = project(&[("pkg/a.kt", types), ("pkg/b.kt", uses)], &[("pkg/a.kt", gone)]);
        // A member of the object that is gone says nothing more than the object.
        let told: Vec<_> = find(&dir, &["pkg/a.kt"]).into_iter().filter(|l| l.2 != "Registry.add").collect();
        assert_eq!(
            told,
            [
                ("pkg/b.kt".to_owned(), 4, "CardView".to_owned(), "declared in pkg/a.kt:3".to_owned()),
                ("pkg/b.kt".to_owned(), 5, "Handler".to_owned(), "declared in pkg/a.kt:6".to_owned()),
                ("pkg/b.kt".to_owned(), 6, "Point".to_owned(), "declared in pkg/a.kt:4".to_owned()),
                ("pkg/b.kt".to_owned(), 6, "Registry".to_owned(), "declared in pkg/a.kt:5".to_owned()),
            ]
        );
        // A `val` of the package, used bare in the other file.
        let values = "package sample.pkg\n\nval topLimit = 10\n\nfun keep(): Int { return 0 }\n";
        let reads = "package sample.pkg\n\nfun f(): Int {\n    return topLimit\n}\n";
        let dir = project(&[("pkg/a.kt", values), ("pkg/b.kt", reads)], &[("pkg/a.kt", gone)]);
        assert_eq!(find(&dir, &["pkg/a.kt"]), [("pkg/b.kt".to_owned(), 4, "topLimit".to_owned(), "declared in pkg/a.kt:3".to_owned())]);
        // Imported by name, and by a star, from another package.
        let imported = "package other\n\nimport sample.pkg.helper\n\nfun g(): Int { return helper(3) }\n";
        let dir = project(&[("pkg/a.kt", a), ("other/c.kt", imported)], &[("pkg/a.kt", gone)]);
        assert_eq!(find(&dir, &["pkg/a.kt"]), [("other/c.kt".to_owned(), 5, "helper".to_owned(), "declared in pkg/a.kt:3".to_owned())]);
        let starred = "package other\n\nimport sample.pkg.*\n\nfun g(): Int { return helper(3) }\n";
        let dir = project(&[("pkg/a.kt", a), ("other/c.kt", starred)], &[("pkg/a.kt", gone)]);
        assert_eq!(find(&dir, &["pkg/a.kt"]), [("other/c.kt".to_owned(), 5, "helper".to_owned(), "declared in pkg/a.kt:3".to_owned())]);
        let dir = project(&[("pkg/a.kt", a), ("other/c.kt", imported)], &[("pkg/a.kt", a)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
    }

    #[test]
    fn a_kotlin_name_declared_shadowed_or_expect_elsewhere_is_not_told() {
        let a = "package sample.pkg\n\nfun helper(x: Int): Int { return x }\n";
        let gone = "package sample.pkg\n";
        // Declared again in the package: nothing is lost.
        let dir = project(
            &[("pkg/a.kt", a), ("pkg/b.kt", "package sample.pkg\n\nfun f(): Int { return helper(2) }\n")],
            &[("pkg/a.kt", gone), ("pkg/b.kt", "package sample.pkg\n\nfun helper(x: Int): Int { return x }\n\nfun f(): Int { return helper(2) }\n")],
        );
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        // A parameter binds in its function only; the use in the other function is told.
        let shadowed = "package sample.pkg\n\nfun g(helper: Int): Int { return helper }\n\nfun f(): Int { return helper(2) }\n";
        let dir = project(&[("pkg/a.kt", a), ("pkg/b.kt", shadowed)], &[("pkg/a.kt", gone)]);
        assert_eq!(find(&dir, &["pkg/a.kt"]), [("pkg/b.kt".to_owned(), 5, "helper".to_owned(), "declared in pkg/a.kt:3".to_owned())]);
        // Bound in the function that uses it: silence.
        let bound = "package sample.pkg\n\nfun f(helper: Int): Int { return helper }\n";
        let dir = project(&[("pkg/a.kt", a), ("pkg/b.kt", bound)], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        // In another package, with no import of the name: silence.
        let dir = project(&[("pkg/a.kt", a), ("other/c.kt", "package other\n\nfun g(): Int { return helper(2) }\n")], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        // `expect` and `actual` are not told.
        let expect = "package sample.pkg\n\nexpect fun helper(x: Int): Int\n";
        let dir = project(&[("pkg/a.kt", expect), ("pkg/b.kt", "package sample.pkg\n\nfun f(): Int { return helper(2) }\n")], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        let actual = "package sample.pkg\n\nactual fun helper(x: Int): Int { return x }\n";
        let dir = project(&[("pkg/a.kt", actual), ("pkg/b.kt", "package sample.pkg\n\nfun f(): Int { return helper(2) }\n")], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        // Written by a tool: silence.
        let dir = project(&[("pkg/a.kt", a), ("pkg/b.kt", "// Code generated by protoc. DO NOT EDIT.\npackage sample.pkg\n\nfun f(): Int { return helper(2) }\n")], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        // A file of the package not read whole: silence.
        let dir = project(&[("pkg/a.kt", a), ("pkg/b.kt", "package sample.pkg\n\nfun f(): Int { return helper( }\n")], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
        // A private top-level name was never seen from another file.
        let private_file = "package sample.pkg\n\nprivate fun helper(x: Int): Int { return x }\n";
        let dir = project(&[("pkg/a.kt", private_file), ("pkg/b.kt", "package sample.pkg\n\nfun f(): Int { return helper(2) }\n")], &[("pkg/a.kt", gone)]);
        assert!(find(&dir, &["pkg/a.kt"]).is_empty());
    }

    #[test]
    fn a_member_called_through_its_type_is_lost() {
        let before = "public static class Helper\n{\n    public static int Twice(int x) => x * 2;\n}\n\npublic class Runner\n{\n    public int Run()\n    {\n        return Helper.Twice(21);\n    }\n}\n";
        let after = before.replace("int Twice(", "int Doubled(");
        let dir = project(&[("Prog.cs", before)], &[("Prog.cs", &after)]);
        assert_eq!(find(&dir, &["Prog.cs"]), [("Prog.cs".to_owned(), 10, "Helper.Twice".to_owned(), "declared in Prog.cs:3".to_owned())]);
        // Through a value made with `new`, its type is written there.
        let valued = before.replace("return Helper.Twice(21);", "var g = new Helper();\n        return g.Twice(21);");
        let valued_after = valued.replace("int Twice(", "int Doubled(");
        let dir = project(&[("Prog.cs", &valued)], &[("Prog.cs", &valued_after)]);
        assert_eq!(find(&dir, &["Prog.cs"]), [("Prog.cs".to_owned(), 11, "g.Twice".to_owned(), "declared in Prog.cs:3".to_owned())]);
        // A second type of the same name: which one is called is not known.
        let other = "public static class Helper\n{\n    public static int Triple(int x) => x * 3;\n}\n";
        let dir = project(&[("Prog.cs", before), ("Other.cs", other)], &[("Prog.cs", &after)]);
        assert!(find(&dir, &["Prog.cs"]).is_empty());
        // The base still gives the name.
        let based = "class Base:\n    @staticmethod\n    def twice(x):\n        return x * 2\n\n\nclass Helper(Base):\n    @staticmethod\n    def twice(x):\n        return x * 2\n\n\nvalue = Helper.twice(21)\n";
        let based_after = "class Base:\n    @staticmethod\n    def twice(x):\n        return x * 2\n\n\nclass Helper(Base):\n    @staticmethod\n    def doubled(x):\n        return x * 2\n\n\nvalue = Helper.twice(21)\n";
        let dir = project(&[("prog.py", based)], &[("prog.py", based_after)]);
        assert!(find(&dir, &["prog.py"]).is_empty(), "given by the base");
        let dir = project(&[("prog.py", based)], &[("prog.py", &based_after.replace("class Base:\n    @staticmethod\n    def twice(x):\n        return x * 2\n", "class Base:\n    pass\n"))]);
        assert_eq!(find(&dir, &["prog.py"]), [("prog.py".to_owned(), 11, "Helper.twice".to_owned(), "declared in prog.py:9".to_owned())]);
    }

    #[test]
    fn a_macro_taken_from_a_header_is_still_used() {
        let dir = project(
            &[("macro.h", "#define TWICE(x) ((x) + (x))\n"), ("macro.c", "#include \"macro.h\"\n\nint quad(int x) { return TWICE(TWICE(x)); }\n")],
            &[("macro.h", "")],
        );
        assert_eq!(find(&dir, &["macro.h"]), [("macro.c".to_owned(), 3, "TWICE".to_owned(), "declared in macro.h:1".to_owned())]);
        // Defined again where it is used, or by the build: nothing is lost.
        let dir = project(
            &[("macro.h", "#define TWICE(x) ((x) + (x))\n"), ("macro.c", "#include \"macro.h\"\n\nint quad(int x) { return TWICE(TWICE(x)); }\n")],
            &[("macro.h", ""), ("macro.c", "#include \"macro.h\"\n\n#define TWICE(x) ((x) + (x))\nint quad(int x) { return TWICE(TWICE(x)); }\n")],
        );
        assert!(find(&dir, &["macro.h"]).is_empty());
        let dir = project(
            &[("macro.h", "#define TWICE(x) ((x) + (x))\n"), ("macro.c", "#include \"macro.h\"\n\nint quad(int x) { return TWICE(TWICE(x)); }\n")],
            &[("macro.h", ""), ("Makefile", "CFLAGS = -DTWICE\n")],
        );
        assert!(find(&dir, &["macro.h"]).is_empty());
        // Asked for in `#ifdef`, not used.
        let dir = project(
            &[("macro.h", "#define TWICE(x) ((x) + (x))\n"), ("macro.c", "#include \"macro.h\"\n\n#ifdef TWICE\nint quad(int x) { return x; }\n#endif\n")],
            &[("macro.h", "")],
        );
        assert!(find(&dir, &["macro.h"]).is_empty());
    }

    #[test]
    fn a_name_imported_in_php_is_lost_when_its_file_loses_it() {
        let lib = "<?php\nnamespace App\\Lib;\nfunction alpha(int $x): int { return $x * 2; }\nfunction keep(): int { return 1; }\n";
        let app = "<?php\nuse function App\\Lib\\alpha;\nfunction run(int $x): int { return alpha($x); }\n";
        let dir = project(&[("lib.php", lib), ("app.php", app)], &[("lib.php", "<?php\nnamespace App\\Lib;\nfunction keep(): int { return 1; }\n")]);
        assert_eq!(find(&dir, &["lib.php"]), [("app.php".to_owned(), 2, "alpha".to_owned(), "declared in lib.php:3".to_owned())]);
        // Still declared there: nothing is lost.
        let dir = project(&[("lib.php", lib), ("app.php", app)], &[("lib.php", lib)]);
        assert!(find(&dir, &["lib.php"]).is_empty());
    }

    #[test]
    fn a_rust_name_is_lost_from_a_plain_use_and_a_called_path() {
        let util = "pub fn beta(x: i32) -> i32 { x * 2 }\npub fn keep() -> i32 { 1 }\n";
        let gone = "pub fn keep() -> i32 { 1 }\n";
        // Imported by a plain path of the crate.
        let main = "mod util;\nuse util::beta;\nfn main() { let _ = beta(3); }\n";
        let dir = project(&[("util.rs", util), ("main.rs", main)], &[("util.rs", gone)]);
        assert_eq!(find(&dir, &["util.rs"]), [("main.rs".to_owned(), 2, "beta".to_owned(), "declared in util.rs:1".to_owned())]);
        let dir = project(&[("util.rs", util), ("main.rs", main)], &[("util.rs", util)]);
        assert!(find(&dir, &["util.rs"]).is_empty());
        // Called by its path, with no use at all.
        let main = "mod util;\nfn main() { let _ = util::beta(3); }\n";
        let dir = project(&[("util.rs", util), ("main.rs", main)], &[("util.rs", gone)]);
        assert_eq!(find(&dir, &["util.rs"]), [("main.rs".to_owned(), 2, "util::beta".to_owned(), "declared in util.rs:1".to_owned())]);
        let dir = project(&[("util.rs", util), ("main.rs", main)], &[("util.rs", util)]);
        assert!(find(&dir, &["util.rs"]).is_empty());
        // Imported from the module above.
        let lib = "pub fn page() -> u8 { 1 }\nmod app;\n";
        let app = "use super::page;\npub fn run() -> u8 { page() }\n";
        let dir = project(&[("src/lib.rs", lib), ("src/app/mod.rs", app)], &[("src/lib.rs", "mod app;\n")]);
        assert_eq!(find(&dir, &["src/lib.rs"]), [("src/app/mod.rs".to_owned(), 1, "page".to_owned(), "declared in src/lib.rs:1".to_owned())]);
    }

    #[test]
    fn a_static_method_is_lost_to_its_importers_and_its_own_class() {
        // `import static` in Java.
        let helper = "package pkg;\npublic class Helper {\n    public static int gamma(int x) { return x * 2; }\n    public static int keep() { return 1; }\n}\n";
        let app = "package app;\nimport static pkg.Helper.gamma;\npublic class App {\n    public int run(int x) { return gamma(x); }\n}\n";
        let dir = project(&[("Helper.java", helper), ("App.java", app)], &[("Helper.java", &helper.replace("    public static int gamma(int x) { return x * 2; }\n", ""))]);
        assert_eq!(find(&dir, &["Helper.java"]), [("App.java".to_owned(), 2, "gamma".to_owned(), "declared in Helper.java:3".to_owned())]);
        let dir = project(&[("Helper.java", helper), ("App.java", app)], &[("Helper.java", helper)]);
        assert!(find(&dir, &["Helper.java"]).is_empty());
        // Called by `this.` inside its own class.
        let own = "package pkg;\npublic class Helper {\n    public int gamma(int x) { return x * 2; }\n    public int run(int x) { return this.gamma(x); }\n}\n";
        let dir = project(&[("Helper.java", own)], &[("Helper.java", &own.replace("    public int gamma(int x) { return x * 2; }\n", ""))]);
        assert_eq!(find(&dir, &["Helper.java"]), [("Helper.java".to_owned(), 3, "this.gamma".to_owned(), "declared in Helper.java:3".to_owned())]);
        // Given by the base in the project: nothing is lost. Not in it: nothing is said.
        let based = "package pkg;\nclass Base {\n    public int gamma(int x) { return x * 2; }\n}\npublic class Helper extends Base {\n    public int gamma(int x) { return x * 3; }\n    public int run(int x) { return this.gamma(x); }\n}\n";
        let dir = project(&[("Helper.java", based)], &[("Helper.java", &based.replace("    public int gamma(int x) { return x * 3; }\n", ""))]);
        assert!(find(&dir, &["Helper.java"]).is_empty(), "given by the base");
        let dir = project(&[("Helper.java", &own.replace("public class Helper {", "public class Helper extends External {"))], &[("Helper.java", &own.replace("public class Helper {", "public class Helper extends External {").replace("    public int gamma(int x) { return x * 2; }\n", ""))]);
        assert!(find(&dir, &["Helper.java"]).is_empty(), "the base is not in the project");
        // `using static` in C#.
        let helper_cs = "namespace Lib {\n    public static class Helper {\n        public static int Delta(int x) => x * 2;\n        public static int Keep() => 1;\n    }\n}\n";
        let app_cs = "using static Lib.Helper;\npublic class App {\n    public int Run(int x) => Delta(x);\n}\n";
        let dir = project(&[("Helper.cs", helper_cs), ("App.cs", app_cs)], &[("Helper.cs", &helper_cs.replace("        public static int Delta(int x) => x * 2;\n", ""))]);
        assert_eq!(find(&dir, &["Helper.cs"]), [("App.cs".to_owned(), 1, "Delta".to_owned(), "declared in Helper.cs:3".to_owned())]);
        // `$this->` in PHP and `self.` in Rust, inside the type itself.
        let php = "<?php\nclass Helper {\n    private function gamma(int $x): int { return $x * 2; }\n    public function run(int $x): int { return $this->gamma($x); }\n}\n";
        let dir = project(&[("Helper.php", php)], &[("Helper.php", &php.replace("    private function gamma(int $x): int { return $x * 2; }\n", ""))]);
        assert_eq!(find(&dir, &["Helper.php"]), [("Helper.php".to_owned(), 3, "$this->gamma".to_owned(), "declared in Helper.php:3".to_owned())]);
        let dir = project(&[("Helper.php", php)], &[("Helper.php", php)]);
        assert!(find(&dir, &["Helper.php"]).is_empty());
        let rs = "struct Helper;\nimpl Helper {\n    fn gamma(&self, x: i32) -> i32 { x * 2 }\n    fn run(&self, x: i32) -> i32 { self.gamma(x) }\n}\n";
        let dir = project(&[("helper.rs", rs)], &[("helper.rs", &rs.replace("    fn gamma(&self, x: i32) -> i32 { x * 2 }\n", ""))]);
        assert_eq!(find(&dir, &["helper.rs"]), [("helper.rs".to_owned(), 3, "self.gamma".to_owned(), "declared in helper.rs:3".to_owned())]);
    }

    #[test]
    fn a_static_method_is_lost_beside_a_same_named_type_in_another_language() {
        let helper_java = "package pkg;\npublic class Helper {\n    public static int gamma(int x) { return x * 2; }\n    public static int keep() { return 1; }\n}\n";
        let app_java = "package app;\nimport static pkg.Helper.gamma;\npublic class App {\n    public int run(int x) { return gamma(x); }\n}\n";
        let helper_cs = "namespace Lib {\n    public static class Helper {\n        public static int Delta(int x) => x * 2;\n        public static int Keep() => 1;\n    }\n}\n";
        let app_cs = "using static Lib.Helper;\npublic class App {\n    public int Run(int x) => Delta(x);\n}\n";
        let helper_ts = "export class Helper {\n  static gamma(x: number): number { return x * 2; }\n  static keep(): number { return 1; }\n}\n";
        let app_ts = "import { Helper } from './helper';\nexport function run(x: number): number { return Helper.gamma(x); }\n";
        let base = [
            ("Helper.java", helper_java),
            ("App.java", app_java),
            ("Helper.cs", helper_cs),
            ("App.cs", app_cs),
            ("helper.ts", helper_ts),
            ("app.ts", app_ts),
        ];
        let dir = project(
            &base,
            &[
                ("Helper.java", &helper_java.replace("    public static int gamma(int x) { return x * 2; }\n", "")),
                ("Helper.cs", &helper_cs.replace("        public static int Delta(int x) => x * 2;\n", "")),
                ("helper.ts", &helper_ts.replace("  static gamma(x: number): number { return x * 2; }\n", "")),
            ],
        );
        assert_eq!(
            find(&dir, &["Helper.java", "Helper.cs", "helper.ts"]),
            [
                ("App.cs".to_owned(), 1, "Delta".to_owned(), "declared in Helper.cs:3".to_owned()),
                ("App.java".to_owned(), 2, "gamma".to_owned(), "declared in Helper.java:3".to_owned()),
                ("app.ts".to_owned(), 2, "Helper.gamma".to_owned(), "declared in helper.ts:2".to_owned()),
            ]
        );
        let dir = project(&base, &[("Helper.java", helper_java), ("Helper.cs", helper_cs), ("helper.ts", helper_ts)]);
        assert!(find(&dir, &["Helper.java", "Helper.cs", "helper.ts"]).is_empty());
    }

    #[test]
    fn a_module_member_taken_out_is_lost_to_its_users() {
        let mathlib = "function dbl(x) { return x * 2; }\nmodule.exports = { dbl };\n";
        let app = "const mathlib = require(\"./mathlib\");\nconsole.log(mathlib.dbl(2));\n";
        let renamed = "function dblRenamed(x) { return x * 2; }\nmodule.exports = { dblRenamed };\n";
        let dir = project(&[("mathlib.js", mathlib), ("app.js", app)], &[("mathlib.js", renamed)]);
        assert_eq!(find(&dir, &["mathlib.js"]), [("app.js".to_owned(), 2, "mathlib.dbl".to_owned(), "declared in mathlib.js:2".to_owned())]);
        let dir = project(&[("mathlib.js", mathlib), ("app.js", app)], &[("mathlib.js", mathlib)]);
        assert!(find(&dir, &["mathlib.js"]).is_empty());
        // A spread may still give the name: silence.
        let spread = "function dblRenamed(x) { return x * 2; }\nconst other = { dblRenamed };\nmodule.exports = { ...other };\n";
        let dir = project(&[("mathlib.js", mathlib), ("app.js", app)], &[("mathlib.js", spread)]);
        assert!(find(&dir, &["mathlib.js"]).is_empty());
        // The same names given, written on several lines: nothing is lost.
        let (one, several) = ("function dbl(x) { return x; }\nexport { dbl };\n", "function dbl(x) { return x; }\nexport {\n  dbl, // twice\n};\n");
        let star = "import * as mathlib from \"./mathlib\";\nconsole.log(mathlib.dbl(2));\n";
        let dir = project(&[("mathlib.js", one), ("app.js", star)], &[("mathlib.js", several)]);
        assert!(find(&dir, &["mathlib.js"]).is_empty());
        // An optional call asks only whether it is there: silence.
        let guarded = "const mathlib = require(\"./mathlib\");\nconsole.log(mathlib.dbl?.(2));\n";
        let dir = project(&[("mathlib.js", mathlib), ("app.js", guarded)], &[("mathlib.js", renamed)]);
        assert!(find(&dir, &["mathlib.js"]).is_empty());
        // In Python, by an alias and by the full dotted path.
        let util = "def helper(x):\n    return x + 1\n";
        let main = "import util as u\n\ndef run():\n    return u.helper(1)\n";
        let util_now = "def help2(x):\n    return x + 1\n";
        let dir = project(&[("util.py", util), ("main.py", main)], &[("util.py", util_now)]);
        assert_eq!(find(&dir, &["util.py"]), [("main.py".to_owned(), 4, "u.helper".to_owned(), "declared in util.py:1".to_owned())]);
        let dotted = "import pkg.util\n\ndef run():\n    return pkg.util.helper(1)\n";
        let dir = project(&[("pkg/__init__.py", ""), ("pkg/util.py", util), ("main.py", dotted)], &[("pkg/util.py", util_now)]);
        assert_eq!(find(&dir, &["pkg/util.py"]), [("main.py".to_owned(), 4, "pkg.util.helper".to_owned(), "declared in pkg/util.py:1".to_owned())]);
        // A `__getattr__` may still give it: silence.
        let getattr = "def help2(x):\n    return x + 1\n\ndef __getattr__(name):\n    return help2\n";
        let dir = project(&[("util.py", util), ("main.py", main)], &[("util.py", getattr)]);
        assert!(find(&dir, &["util.py"]).is_empty());
    }

    #[test]
    fn a_static_member_still_given_by_a_parent_is_not_lost() {
        let field = "<?php\nnamespace App;\nabstract class Field {\n    public static function make(string $name): string {\n        return $name;\n    }\n}\n";
        let input = "<?php\nnamespace App;\nclass TextInput extends Field {}\n";
        let form = "<?php\nnamespace App;\nfunction build(): string {\n    return TextInput::make(\"title\");\n}\n";
        // Not told today: the file that calls it names neither the parent nor
        // a file that changed. Only the silences are held here.
        let dir = project(&[("Field.php", field), ("TextInput.php", input), ("Form.php", form)], &[("Field.php", field)]);
        assert!(find(&dir, &["Field.php"]).is_empty());
        // `__callStatic` still answers: silence.
        let magic = "<?php\nnamespace App;\nabstract class Field {\n    public static function makeRenamed(string $name): string {\n        return $name;\n    }\n    public static function __callStatic($name, $args) { return \"\"; }\n}\n";
        let dir = project(&[("Field.php", field), ("TextInput.php", input), ("Form.php", form)], &[("Field.php", &magic)]);
        assert!(find(&dir, &["Field.php"]).is_empty(), "answered by __callStatic");
        // A parent outside the project may still give it: silence.
        let outside = "<?php\nnamespace App;\nclass TextInput extends ExternalField {}\n";
        let dir = project(
            &[("Field.php", field), ("TextInput.php", &outside.replace("ExternalField", "Field")), ("Form.php", form)],
            &[("Field.php", &field.replace("function make(", "function makeRenamed(")), ("TextInput.php", outside)],
        );
        assert!(find(&dir, &["Field.php", "TextInput.php"]).is_empty(), "the parent is not in the project");
    }

    #[test]
    fn a_swift_static_member_is_lost_inside_its_type_and_through_a_reexport() {
        let pkg = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"App\", targets: [.target(name: \"Lib\"), .target(name: \"Kit\"), .target(name: \"App\")])\n";
        let calc = "struct Calc {\n    static func double(_ x: Int) -> Int { return x * 2 }\n    func callIt() -> Int { return Self.double(3) }\n    func keep() -> Int { return 0 }\n}\nfunc helper(_ x: Int) -> Int { return x + 1 }\nfunc topKeep() -> Int { return 0 }\n";
        let kit = "@_exported import Lib\n";
        let main = "import Kit\nfunc entry() -> Int { return Calc.double(5) }\nfunc other() -> Int { return helper(2) }\n";
        let gone = "struct Calc {\n    static func twice(_ x: Int) -> Int { return x * 2 }\n    func callIt() -> Int { return Self.double(3) }\n    func keep() -> Int { return 0 }\n}\nfunc topKeep() -> Int { return 0 }\n";
        let base = [
            ("Package.swift", pkg),
            ("Sources/Lib/calc.swift", calc),
            ("Sources/Kit/re.swift", kit),
            ("Sources/App/main.swift", main),
        ];
        let dir = project(&base, &[("Sources/Lib/calc.swift", gone)]);
        assert_eq!(
            find(&dir, &["Sources/Lib/calc.swift"]),
            [
                ("Sources/App/main.swift".to_owned(), 2, "Calc.double".to_owned(), "declared in Sources/Lib/calc.swift:2".to_owned()),
                ("Sources/Lib/calc.swift".to_owned(), 3, "Self.double".to_owned(), "declared in Sources/Lib/calc.swift:2".to_owned()),
            ]
        );
        let dir = project(&base, &[("Sources/Lib/calc.swift", calc)]);
        assert!(find(&dir, &["Sources/Lib/calc.swift"]).is_empty());
    }

    #[test]
    fn a_member_on_a_typed_value_is_lost_in_each_language() {
        // C#: a field and a parameter of the type.
        let cs = "class Conn {\n    internal int ReadRaw() { return 1; }\n    internal int Keep() { return 2; }\n}\nclass Reader {\n    Conn _c = new Conn();\n    internal int Read(Conn c) { return _c.ReadRaw() + c.ReadRaw(); }\n}\n";
        let cs_now = cs.replace("int ReadRaw(", "int ReadBytes(");
        let dir = project(&[("Conn.cs", cs)], &[("Conn.cs", &cs_now)]);
        assert_eq!(
            find(&dir, &["Conn.cs"]),
            [
                ("Conn.cs".to_owned(), 7, "_c.ReadRaw".to_owned(), "declared in Conn.cs:2".to_owned()),
                ("Conn.cs".to_owned(), 7, "c.ReadRaw".to_owned(), "declared in Conn.cs:2".to_owned()),
            ]
        );
        let dir = project(&[("Conn.cs", cs)], &[("Conn.cs", cs)]);
        assert!(find(&dir, &["Conn.cs"]).is_empty());
        // An extension method still gives it: silence.
        let cs_ext = format!("{cs}static class Ext {{\n    internal static int ReadRaw(this Conn c) {{ return 0; }}\n}}\n");
        let dir = project(&[("Conn.cs", &cs_ext)], &[("Conn.cs", &cs_ext.replace("int ReadRaw() { return 1; }", "int ReadBytes() { return 1; }"))]);
        assert!(find(&dir, &["Conn.cs"]).is_empty(), "given by an extension");
        // Java: a parameter.
        let java = "class Conn {\n    int readRaw() { return 1; }\n    int keep() { return 2; }\n}\nclass Reader {\n    int read(Conn c) { return c.readRaw(); }\n}\n";
        let dir = project(&[("Reader.java", java)], &[("Reader.java", &java.replace("int readRaw(", "int readBytes("))]);
        assert_eq!(find(&dir, &["Reader.java"]), [("Reader.java".to_owned(), 6, "c.readRaw".to_owned(), "declared in Reader.java:2".to_owned())]);
        // TypeScript: a parameter, and an index signature that may still give it.
        let ts = "class Conn {\n  readRaw(): number { return 1; }\n  keep(): number { return 2; }\n}\nfunction read(c: Conn): number { return c.readRaw(); }\n";
        let dir = project(&[("conn.ts", ts)], &[("conn.ts", &ts.replace("readRaw(): number", "readBytes(): number"))]);
        assert_eq!(find(&dir, &["conn.ts"]), [("conn.ts".to_owned(), 5, "c.readRaw".to_owned(), "declared in conn.ts:2".to_owned())]);
        let ts_indexed = "class Conn {\n  [key: string]: unknown;\n  readBytes(): number { return 1; }\n}\nfunction read(c: Conn): number { return c.readRaw(); }\n";
        let dir = project(&[("conn.ts", ts)], &[("conn.ts", ts_indexed)]);
        assert!(find(&dir, &["conn.ts"]).is_empty(), "an index signature may give it");
        // An interface that became an alias made of other types may still give it.
        let job = "interface Job {\n  archive: string;\n  key: string;\n}\nexport function size(job: Job): number { return job.archive.length; }\n";
        for now in ["interface Base {\n  key: string;\n}\ntype Job = Base & ({ archive: string } | { path: string });\n", "type Job = Omit<Base, \"path\">;\n"] {
            let now = format!("{now}{}", &job[job.find("export").unwrap()..]);
            let dir = project(&[("job.ts", job)], &[("job.ts", &now)]);
            assert!(find(&dir, &["job.ts"]).is_empty(), "{now}");
        }
        assert!(super::composed("type A<T = B> = { a: T | null } & C") && super::composed("type A = Pick<B, \"c\">") && !super::composed("type A<T = B> = { a: T | null; f: () => void };"));
        // PHP: a typed parameter.
        let php = "<?php\nclass Conn {\n    public function readRaw(): int { return 1; }\n    public function keep(): int { return 2; }\n}\nfunction read(Conn $c): int { return $c->readRaw(); }\n";
        let dir = project(&[("conn.php", php)], &[("conn.php", &php.replace("function readRaw(", "function readBytes("))]);
        assert_eq!(find(&dir, &["conn.php"]), [("conn.php".to_owned(), 6, "$c->readRaw".to_owned(), "declared in conn.php:3".to_owned())]);
        // Rust: a reference parameter.
        let rs = "struct Conn;\nimpl Conn {\n    fn read_raw(&self) -> i32 { 1 }\n    fn keep(&self) -> i32 { 2 }\n}\nfn read(c: &Conn) -> i32 { c.read_raw() }\n";
        let rs_now = rs.replace("    fn read_raw(&self) -> i32 { 1 }\n", "");
        let dir = project(&[("conn.rs", rs)], &[("conn.rs", &rs_now)]);
        assert_eq!(find(&dir, &["conn.rs"]), [("conn.rs".to_owned(), 5, "c.read_raw".to_owned(), "declared in conn.rs:3".to_owned())]);
        // Swift: a parameter.
        let swift = "struct Conn {\n    func readRaw() -> Int { return 1 }\n    func keep() -> Int { return 2 }\n}\nfunc read(_ c: Conn) -> Int { return c.readRaw() }\n";
        let dir = project(&[("conn.swift", swift)], &[("conn.swift", &swift.replace("func readRaw(", "func readBytes("))]);
        assert_eq!(find(&dir, &["conn.swift"]), [("conn.swift".to_owned(), 5, "c.readRaw".to_owned(), "declared in conn.swift:2".to_owned())]);
        // Python: `self` in its class, and an annotated parameter.
        let py = "class Conn:\n    def read_raw(self):\n        return 1\n    def keep(self):\n        return 2\n    def read(self):\n        return self.read_raw()\n\ndef read(c: Conn):\n    return c.read_raw()\n";
        let dir = project(&[("conn.py", py)], &[("conn.py", &py.replace("def read_raw(", "def read_bytes("))]);
        assert_eq!(
            find(&dir, &["conn.py"]),
            [
                ("conn.py".to_owned(), 7, "self.read_raw".to_owned(), "declared in conn.py:2".to_owned()),
                ("conn.py".to_owned(), 10, "c.read_raw".to_owned(), "declared in conn.py:2".to_owned()),
            ]
        );
    }

    #[test]
    fn a_kotlin_member_on_a_typed_parameter_is_lost() {
        let service = "package demo\nclass UserService {\n    fun loadUser(id: Int): String { return id.toString() }\n    fun keep(): String { return \"k\" }\n}\nfun caller(svc: UserService): String {\n    return svc.loadUser(1)\n}\n";
        let other = "package demo\nfun externalCall(svc: UserService): String {\n    return svc.loadUser(2)\n}\n";
        let dir = project(
            &[("src/Service.kt", service), ("src/Other.kt", other)],
            &[("src/Service.kt", &service.replace("fun loadUser(", "fun fetchUser("))],
        );
        assert_eq!(
            find(&dir, &["src/Service.kt"]),
            [
                ("src/Other.kt".to_owned(), 3, "svc.loadUser".to_owned(), "declared in src/Service.kt:3".to_owned()),
                ("src/Service.kt".to_owned(), 7, "svc.loadUser".to_owned(), "declared in src/Service.kt:3".to_owned()),
            ]
        );
        let dir = project(&[("src/Service.kt", service), ("src/Other.kt", other)], &[("src/Service.kt", service)]);
        assert!(find(&dir, &["src/Service.kt"]).is_empty());
        // An extension in the project still gives it: silence.
        let extended = format!("{}fun UserService.loadUser(id: Int): String {{ return \"x\" }}\n", service.replace("fun loadUser(", "fun fetchUser("));
        let dir = project(&[("src/Service.kt", service), ("src/Other.kt", other)], &[("src/Service.kt", &extended)]);
        assert!(find(&dir, &["src/Service.kt"]).is_empty(), "given by an extension");
    }

    #[test]
    fn a_package_function_is_lost_to_its_callers() {
        let util = "package util\n\nfunc Beta(x int) int { return x * 2 }\nfunc Keep() int { return 1 }\n";
        let main = "package main\n\nimport \"example.com/x/util\"\n\nfunc main() { _ = util.Beta(3) }\n";
        let base = [("go.mod", "module example.com/x\n\ngo 1.22\n"), ("util/util.go", util), ("main.go", main)];
        let dir = project(&base, &[("util/util.go", "package util\n\nfunc Keep() int { return 1 }\n")]);
        assert_eq!(find(&dir, &["util/util.go"]), [("main.go".to_owned(), 5, "util.Beta".to_owned(), "declared in util/util.go:3".to_owned())]);
        let dir = project(&base, &[("util/util.go", util)]);
        assert!(find(&dir, &["util/util.go"]).is_empty());
    }

    #[test]
    fn a_module_method_is_lost_to_its_callers() {
        let helper = "module Helper\n  def self.gamma(x)\n    x * 2\n  end\n\n  def self.keep\n    1\n  end\nend\n";
        let app = "def run(x)\n  Helper.gamma(x)\nend\n";
        let dir = project(&[("helper.rb", helper), ("app.rb", app)], &[("helper.rb", "module Helper\n  def self.keep\n    1\n  end\nend\n")]);
        assert_eq!(find(&dir, &["helper.rb"]), [("app.rb".to_owned(), 2, "Helper.gamma".to_owned(), "declared in helper.rb:2".to_owned())]);
        let dir = project(&[("helper.rb", helper), ("app.rb", app)], &[("helper.rb", helper)]);
        assert!(find(&dir, &["helper.rb"]).is_empty());
        // An instance method is not what `Helper.gamma` calls.
        let plain = "module Helper\n  def gamma(x)\n    x * 2\n  end\n\n  def keep\n    1\n  end\nend\n";
        let dir = project(&[("helper.rb", plain), ("app.rb", app)], &[("helper.rb", "module Helper\n  def keep\n    1\n  end\nend\n")]);
        assert!(find(&dir, &["helper.rb"]).is_empty());
    }

    #[test]
    fn a_name_bound_in_one_scope_is_lost_in_another() {
        let base = [("a.py", "def helper(x):\n    return x + 1\n\ndef via(x):\n    return helper(x)\n\nTABLE = {\"helper\": helper}\n")];
        let dir = project(
            &base,
            &[("a.py", "def helper2(x):\n    return x + 1\n\ndef caller(x):\n    helper = lambda v: v + 100\n    return helper(x) * 2\n\ndef via(x):\n    return helper(x)\n\nTABLE = {\"helper\": helper}\n")],
        );
        assert_eq!(
            find(&dir, &["a.py"]),
            [("a.py".to_owned(), 9, "helper".to_owned(), "declared here".to_owned()), ("a.py".to_owned(), 11, "helper".to_owned(), "declared here".to_owned())]
        );
        // A `global` binds the top: nothing is lost.
        let dir = project(&base, &[("a.py", "def make():\n    global helper\n    helper = lambda v: v\n\ndef via(x):\n    return helper(x)\n")]);
        assert!(find(&dir, &["a.py"]).is_empty());
        // A class body binds itself only, not its methods.
        let dir = project(&base, &[("a.py", "class C:\n    helper = 1\n    def m(self, x):\n        return helper(x)\n")]);
        assert_eq!(find(&dir, &["a.py"]), [("a.py".to_owned(), 4, "helper".to_owned(), "declared here".to_owned())]);
        // A comprehension variable binds its comprehension only.
        let dir = project(&base, &[("a.py", "def make(items):\n    return [helper for helper in items]\n\nTABLE = helper\n")]);
        assert_eq!(find(&dir, &["a.py"]), [("a.py".to_owned(), 4, "helper".to_owned(), "declared here".to_owned())]);
        // In TypeScript a block `let` does not reach out of its block, a `var` does reach its function.
        let ts = [("a.ts", "export function page() { return 1; }\nexport function show() { return page(); }\n")];
        let dir = project(&ts, &[("a.ts", "export function show() { { let page = 1; } return page; }\n")]);
        assert_eq!(find(&dir, &["a.ts"]), [("a.ts".to_owned(), 1, "page".to_owned(), "declared here".to_owned())]);
        let dir = project(&ts, &[("a.ts", "export function show() { { var page = 1; } return page; }\n")]);
        assert!(find(&dir, &["a.ts"]).is_empty());
    }

    #[test]
    fn a_python_use_at_load_needs_its_name_above_it() {
        let base_a = "def helper(x):\n    return x + 1\n\ndef caller(x):\n    return helper(x) * 2\n\nTABLE = {\"helper\": helper}\n";
        let base_b = "VALUE = 1\n";
        let now_b = "VALUE = 1\n\ndef helper(x):\n    return x + 1\n";
        let dir = project(
            &[("a.py", base_a), ("b.py", base_b)],
            &[("a.py", "def caller(x):\n    return helper(x) * 2\n\nTABLE = {\"helper\": helper}\n\nfrom b import helper\n"), ("b.py", now_b)],
        );
        assert_eq!(find(&dir, &["a.py", "b.py"]), [("a.py".to_owned(), 4, "helper".to_owned(), "declared here; now in b.py:3".to_owned())]);
        // Imported above the use: nothing is lost.
        let dir = project(
            &[("a.py", base_a), ("b.py", base_b)],
            &[("a.py", "from b import helper\n\ndef caller(x):\n    return helper(x) * 2\n\nTABLE = {\"helper\": helper}\n"), ("b.py", now_b)],
        );
        assert!(find(&dir, &["a.py", "b.py"]).is_empty());
        // Inside a function order does not count.
        let dir = project(
            &[("a.py", "def helper(x):\n    return x + 1\n\ndef caller(x):\n    return helper(x) * 2\n"), ("b.py", base_b)],
            &[("a.py", "def caller(x):\n    return helper(x) * 2\n\nfrom b import helper\n"), ("b.py", now_b)],
        );
        assert!(find(&dir, &["a.py", "b.py"]).is_empty());
        // The base never had the name above the use: not this change that broke it.
        let dir = project(
            &[("a.py", "TABLE = helper\n\ndef helper(x):\n    return x + 1\n"), ("b.py", base_b)],
            &[("a.py", "TABLE = helper\n\nfrom b import helper\n"), ("b.py", now_b)],
        );
        assert!(find(&dir, &["a.py", "b.py"]).is_empty());
        // A conditional import above the use counts where it stands.
        let dir = project(
            &[("a.py", base_a), ("b.py", base_b)],
            &[("a.py", "try:\n    from b import helper\nexcept ImportError:\n    helper = None\n\nTABLE = {\"helper\": helper}\n"), ("b.py", now_b)],
        );
        assert!(find(&dir, &["a.py", "b.py"]).is_empty());
    }

    #[test]
    fn a_name_from_a_star_import_is_lost_when_its_module_stops_giving_it() {
        let base_a = "def helper(x):\n    return x + 1\n\ndef a_user(x):\n    return helper(x)\n";
        let now_a = "def helper2(x):\n    return x + 1\n\ndef a_user(x):\n    return helper2(x)\n";
        let base_b = "from a import *\n\ndef b_user(x):\n    return helper(x)\n";
        let dir = project(&[("a.py", base_a), ("b.py", base_b)], &[("a.py", now_a)]);
        assert_eq!(find(&dir, &["a.py"]), [("b.py".to_owned(), 4, "helper".to_owned(), "declared in a.py:1".to_owned())]);
        // Through a star of the starred module itself.
        let dir = project(&[("a.py", base_a), ("c.py", "from a import *\n"), ("b.py", "from c import *\n\ndef b_user(x):\n    return helper(x)\n")], &[("a.py", now_a)]);
        assert_eq!(find(&dir, &["a.py"]), [("b.py".to_owned(), 4, "helper".to_owned(), "declared in a.py:1".to_owned())]);
        // Still given there: nothing is lost.
        let dir = project(&[("a.py", base_a), ("b.py", base_b)], &[("a.py", base_a)]);
        assert!(find(&dir, &["a.py"]).is_empty());
        // A star of an outside module silences the file.
        let dir = project(&[("a.py", base_a), ("b.py", "from os import *\nfrom a import *\n\ndef b_user(x):\n    return helper(x)\n")], &[("a.py", now_a)]);
        assert!(find(&dir, &["a.py"]).is_empty());
        // Bound in the file itself: nothing is lost through the star.
        let dir = project(&[("a.py", base_a), ("b.py", "from a import *\n\ndef b_user(helper):\n    return helper(x)\n")], &[("a.py", now_a)]);
        assert!(find(&dir, &["a.py"]).is_empty());
        // `__all__` still gives the name, though the definition is gone.
        let listed = "__all__ = [\"helper\"]\n\ndef helper(x):\n    return x + 1\n";
        let dir = project(&[("a.py", listed), ("b.py", base_b)], &[("a.py", "__all__ = [\"helper\"]\n")]);
        assert!(find(&dir, &["a.py"]).is_empty());
    }

    #[test]
    fn what_a_rust_function_or_a_text_binds_is_not_lost() {
        let dir = project(
            &[("src/a.rs", "use crate::state::State;\nfn one() -> State { State::new() }\n"), ("src/state.rs", "pub struct State;\n")],
            &[("src/a.rs", "fn one() -> u8 { 1 }\n#[cfg(test)]\nmod tests {\n    use crate::state::State;\n    fn two() -> State { State::new() }\n}\n")],
        );
        assert!(find(&dir, &["src/a.rs"]).is_empty());
        let dir = project(
            &[("a.ts", "const setLed = (on: boolean) => on;\nexport const api = { setLed };\n")],
            &[("a.ts", "import type { Panel } from './panel';\nexport type Api = Pick<Panel, \"render\" | \"setLed\">;\n"), ("panel.ts", "export interface Panel { render(): void; setLed(on: boolean): void }\n")],
        );
        assert!(find(&dir, &["a.ts"]).is_empty(), "{:?}", find(&dir, &["a.ts"]));
    }

    #[test]
    fn a_type_c_still_declares_is_not_lost() {
        let base = [("src/sum.c", "typedef struct { int n; } sum_t;\nstatic int grow(sum_t *s) { return s->n + 1; }\nint run(sum_t *s) { return grow(s); }\n")];
        let now = "typedef struct { int n; } sum_t;\nstatic int grown(sum_t *s) { return s->n + 1; }\nint run(sum_t *s) { return grow(s); }\n";
        let dir = project(&base, &[("src/sum.c", now)]);
        assert_eq!(find(&dir, &["src/sum.c"]), [("src/sum.c".to_owned(), 3, "grow".to_owned(), "declared here".to_owned())]);
    }

    #[test]
    fn a_read_of_the_table_of_names_makes_none() {
        let told = |rest: &str| {
            let base = format!("def page():\n    return 1\n\ndef show():\n    return page()\n{rest}");
            let now = format!("def paged():\n    return 1\n\ndef show():\n    return page()\n{rest}");
            find(&project(&[("a.py", &base)], &[("a.py", &now)]), &["a.py"]).len()
        };
        assert_eq!(told("# read from env vars (never written)\n"), 1);
        assert_eq!(told("for name, fn in sorted(globals().items()):\n    fn()\n"), 1);
        assert_eq!(told("ARGS = ['exec', 'exec-out']\n"), 1);
        assert_eq!(told("exec(compile('x = 1', 'x', 'exec'), {})\n"), 1);
        assert_eq!(told("if 'x' in globals():\n    pass\n"), 1);
        assert_eq!(told("exec('page = 1')\n"), 0);
        assert_eq!(told("exec('page = 1', globals())\n"), 0);
        assert_eq!(told("globals()['page'] = show\n"), 0);
        assert_eq!(told("globals().update(page=show)\n"), 0);
    }

    #[test]
    fn a_name_python_gives_itself_is_never_unbound() {
        let now = "def a(x: int | None = None) -> bool:\n    return x is None or frozenset([x]) == frozenset() or True\n";
        let dir = project(&[("a.py", "B = 1\n")], &[("a.py", now)]);
        assert!(find(&dir, &["a.py"]).is_empty());
    }

    #[test]
    fn a_bad_import_and_unbound_name_in_written_lines_are_told() {
        let dir = project(
            &[("a.py", "def helper(x):\n    return x + 1\n")],
            &[("b.py", "from a import nosuchthing\n\ndef use_it(x):\n    return nosuchthing(x)\n"), ("c.py", "@dec\ndef wrapped(x):\n    return x\n")],
        );
        assert_eq!(
            find(&dir, &["b.py", "c.py"]),
            [
                ("b.py".to_owned(), 1, "nosuchthing".to_owned(), "imported from a.py, which does not give it".to_owned()),
                ("c.py".to_owned(), 1, "dec".to_owned(), "declared nowhere".to_owned()),
            ]
        );
        // From outside the project, a submodule, or through `__getattr__`: silence.
        let dir = project(&[("a.py", "def helper(x):\n    return x + 1\n")], &[("b.py", "from nosuchmod import thing\n\ndef use_it(x):\n    return thing(x)\n")]);
        assert!(find(&dir, &["b.py"]).is_empty());
        let dir = project(
            &[("a.py", "def helper(x):\n    return x + 1\n"), ("pkg/__init__.py", ""), ("pkg/sub.py", "def sub():\n    return 1\n")],
            &[("b.py", "from pkg import sub\n\ndef use_it(x):\n    return sub()\n")],
        );
        assert!(find(&dir, &["b.py"]).is_empty());
        let dir = project(
            &[("a.py", "def helper(x):\n    return x + 1\n")],
            &[("a.py", "def helper(x):\n    return x + 1\n\ndef __getattr__(name):\n    return None\n"), ("b.py", "from a import nosuchthing\n")],
        );
        assert!(find(&dir, &["a.py", "b.py"]).is_empty());
        // Bound later in the file, caught as a `NameError`, or on a line not written: silence.
        let dir = project(&[("a.py", "def helper(x):\n    return x + 1\n")], &[("c.py", "@dec\ndef wrapped(x):\n    return x\n\ndef dec(fn):\n    return fn\n")]);
        assert!(find(&dir, &["c.py"]).is_empty());
        let dir = project(
            &[("a.py", "def helper(x):\n    return x + 1\n")],
            &[("b.py", "def use_it(x):\n    try:\n        return nosuch(x)\n    except NameError:\n        return 0\n")],
        );
        assert!(find(&dir, &["b.py"]).is_empty());
        let dir = project(&[("c.py", "@dec\ndef wrapped(x):\n    return x\n")], &[("c.py", "@dec\ndef wrapped(x):\n    return x\n\n# note\n")]);
        assert!(find(&dir, &["c.py"]).is_empty());
        // In TypeScript, by a relative path to a file that was read.
        let dir = project(
            &[("a.ts", "export function helper() { return 1; }\n")],
            &[("main.ts", "import { nosuchthing } from './a';\nimport { helper } from './a';\nconsole.log(helper());\n")],
        );
        assert_eq!(find(&dir, &["main.ts"]), [("main.ts".to_owned(), 1, "nosuchthing".to_owned(), "imported from a.ts, which does not give it".to_owned())]);
        // Written there, private, decorated, or in a declaration beside it: silence.
        let dir = project(
            &[("a.py", "__all__ = [\"helper\"]\n\ndef helper(x):\n    return x + 1\n\ndef _own(x):\n    return x\n"), ("vendor/lib/types/__init__.py", "from .image import Image\n"), ("vendor/lib/types/image.py", "class Image:\n    pass\n")],
            &[("b.py", "from a import _own, helper\nfrom types import SimpleNamespace\n\nprint(_own(1), helper(1), SimpleNamespace())\n")],
        );
        assert!(find(&dir, &["b.py"]).is_empty());
        let dir = project(
            &[("page.ts", "import { Component } from '@angular/core';\n\n@Component({ selector: 'page' })\nexport class Page {}\n"), ("index.ts", "export * from './page';\n"), ("guard.js", "export function start() { return 1; }\n"), ("guard.d.ts", "export interface Guard { stop(): void }\nexport function start(): Guard;\n")],
            &[("main.ts", "import { Page } from './page';\nimport { Page as Again } from './index';\nimport { start, type Guard } from './guard.js';\nconst g: Guard = start();\nconsole.log(Page, Again, g);\n")],
        );
        assert!(find(&dir, &["main.ts"]).is_empty(), "{:?}", find(&dir, &["main.ts"]));
        // A declaration file is not read for its names.
        let dir = project(&[("a.d.ts", "export declare function helper(): number;\n")], &[("main.ts", "import { nosuchthing } from './a';\n")]);
        assert!(find(&dir, &["main.ts"]).is_empty());
    }

    #[test]
    fn a_file_deleted_or_moved_in_a_commit_is_lost_to_who_imports_it() {
        let base = [("util.js", "export function greet(name) {\n  return \"hi \" + name;\n}\n"), ("app.js", "import { greet } from \"./util.js\";\nconsole.log(greet(\"world\"));\n")];
        // Deleted, and the deletion committed: told as when it was not committed.
        let dir = project(&base, &[]);
        std::fs::remove_file(dir.path().join("util.js")).unwrap();
        commit_all(&dir);
        assert_eq!(find_at(&dir, "HEAD~1", &["util.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), "declared in util.js:1".to_owned())]);
        // Moved in a commit, and the importer was not updated: told.
        let dir = project(&base, &[]);
        std::fs::rename(dir.path().join("util.js"), dir.path().join("lib.js")).unwrap();
        commit_all(&dir);
        assert_eq!(find_at(&dir, "HEAD~1", &["util.js", "lib.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), "declared in util.js:1; now in lib.js:1".to_owned())]);
        // Moved, and the importer was updated: nothing is lost.
        let dir = project(&base, &[]);
        std::fs::rename(dir.path().join("util.js"), dir.path().join("lib.js")).unwrap();
        write(dir.path(), "app.js", "import { greet } from \"./lib.js\";\nconsole.log(greet(\"world\"));\n");
        commit_all(&dir);
        assert!(find_at(&dir, "HEAD~1", &["util.js", "lib.js"]).is_empty());
        // The path now names another file, by another ending: silence.
        let dir = project(&base, &[]);
        std::fs::rename(dir.path().join("util.js"), dir.path().join("util.ts")).unwrap();
        commit_all(&dir);
        assert!(find_at(&dir, "HEAD~1", &["util.js", "util.ts"]).is_empty());
    }

    #[test]
    fn a_php_type_in_a_deleted_file_is_lost_to_who_writes_it() {
        let helper = "<?php\nnamespace App;\nclass Helper {\n    public const TAG = \"x\";\n}\n";
        let told = ("Helper".to_owned(), "declared in Helper.php:3".to_owned());
        // Still imported by name.
        let use_it = "<?php\nnamespace App\\Sub;\nuse App\\Helper;\necho Helper::TAG;\n";
        let dir = project(&[("Helper.php", helper), ("UseHelper.php", use_it)], &[]);
        std::fs::remove_file(dir.path().join("Helper.php")).unwrap();
        assert_eq!(find(&dir, &["Helper.php"]), [("UseHelper.php".to_owned(), 3, told.0.clone(), told.1.clone())]);
        // Written in full, with no `use` at all.
        let fq = "<?php\nnamespace App\\Sub;\n$x = new \\App\\Helper();\n";
        let dir = project(&[("Helper.php", helper), ("UseHelper.php", fq)], &[]);
        std::fs::remove_file(dir.path().join("Helper.php")).unwrap();
        assert_eq!(find(&dir, &["Helper.php"]), [("UseHelper.php".to_owned(), 3, told.0.clone(), told.1.clone())]);
        // Bare, in its own space.
        let own = "<?php\nnamespace App;\nclass Sub extends Helper {}\n";
        let dir = project(&[("Helper.php", helper), ("UseHelper.php", own)], &[]);
        std::fs::remove_file(dir.path().join("Helper.php")).unwrap();
        assert_eq!(find(&dir, &["Helper.php"]), [("UseHelper.php".to_owned(), 3, told.0.clone(), told.1.clone())]);
        // Renamed in its file: the same telling, in full.
        let dir = project(&[("Helper.php", helper), ("UseHelper.php", fq)], &[("Helper.php", &helper.replace("class Helper", "class HelperRenamed"))]);
        assert_eq!(find(&dir, &["Helper.php"]), [("UseHelper.php".to_owned(), 3, told.0.clone(), told.1.clone())]);
        // Declared again under the same full name, in another file: silence.
        let dir = project(&[("Helper.php", helper), ("UseHelper.php", fq)], &[("Other.php", "<?php\nnamespace App;\nclass Helper {\n    public const TAG = \"y\";\n}\n")]);
        std::fs::remove_file(dir.path().join("Helper.php")).unwrap();
        assert!(find(&dir, &["Helper.php"]).is_empty(), "{:?}", find(&dir, &["Helper.php"]));
        // Bare in another space, with no import: it never stood for this class.
        let other = "<?php\nnamespace App\\Sub;\necho Helper::TAG;\n";
        let dir = project(&[("Helper.php", helper), ("UseHelper.php", other)], &[]);
        std::fs::remove_file(dir.path().join("Helper.php")).unwrap();
        assert!(find(&dir, &["Helper.php"]).is_empty());
        // A trait in a deleted file, taken in a class in full and bare in its own space.
        let tr = "<?php\nnamespace App;\ntrait HelperTrait {\n    public function hi() { return 1; }\n}\n";
        let fq_trait = "<?php\nnamespace App\\Sub;\nclass Consumer {\n    use \\App\\HelperTrait;\n}\n";
        let dir = project(&[("HelperTrait.php", tr), ("Consumer.php", fq_trait)], &[]);
        std::fs::remove_file(dir.path().join("HelperTrait.php")).unwrap();
        assert_eq!(find(&dir, &["HelperTrait.php"]), [("Consumer.php".to_owned(), 4, "HelperTrait".to_owned(), "declared in HelperTrait.php:3".to_owned())], "{:?}", find(&dir, &["HelperTrait.php"]));
        let own_trait = "<?php\nnamespace App;\nclass Consumer {\n    use HelperTrait;\n}\n";
        let dir = project(&[("HelperTrait.php", tr), ("Consumer.php", own_trait)], &[]);
        std::fs::remove_file(dir.path().join("HelperTrait.php")).unwrap();
        assert_eq!(find(&dir, &["HelperTrait.php"]), [("Consumer.php".to_owned(), 4, "HelperTrait".to_owned(), "declared in HelperTrait.php:3".to_owned())]);
    }

    #[test]
    fn an_export_taken_away_is_lost_to_who_imports_it() {
        let app = "import { greet } from \"./lib.js\";\nconsole.log(greet(\"world\"));\n";
        let was = "exported by lib.js:1; still declared there, no longer exported".to_owned();
        // The word `export` alone is taken away.
        let dir = project(&[("lib.js", "export function greet(name) {\n  return \"hi \" + name;\n}\n"), ("app.js", app)], &[("lib.js", "function greet(name) {\n  return \"hi \" + name;\n}\n")]);
        assert_eq!(find(&dir, &["lib.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), was.clone())]);
        // Taken out of a list of exports.
        let dir = project(&[("lib.js", "function greet(name) { return \"hi \" + name; }\nexport { greet };\n"), ("app.js", app)], &[("lib.js", "function greet(name) { return \"hi \" + name; }\n")]);
        assert_eq!(find(&dir, &["lib.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), was.clone())]);
        // Still exported by a list: nothing is lost.
        let dir = project(&[("lib.js", "export function greet(name) { return \"hi \" + name; }\n"), ("app.js", app)], &[("lib.js", "function greet(name) { return \"hi \" + name; }\nexport { greet };\n")]);
        assert!(find(&dir, &["lib.js"]).is_empty(), "{:?}", find(&dir, &["lib.js"]));
        // Still given by a star from a file that gives it: silence. Not given there: told.
        let other = "export function greet(name) { return \"hi \" + name; }\n";
        let dir = project(&[("lib.js", "export function greet(name) { return \"hi \" + name; }\n"), ("other.js", other), ("app.js", app)], &[("lib.js", "export * from \"./other.js\";\nfunction greet(name) { return \"hi \" + name; }\n")]);
        assert!(find(&dir, &["lib.js"]).is_empty(), "{:?}", find(&dir, &["lib.js"]));
        let dir = project(&[("lib.js", "export function greet(name) { return \"hi \" + name; }\n"), ("other.js", "export function other(name) { return name; }\n"), ("app.js", app)], &[("lib.js", "export * from \"./other.js\";\nfunction greet(name) { return \"hi \" + name; }\n")]);
        assert_eq!(find(&dir, &["lib.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), was.clone())]);
        // `export default` taken away.
        let dir = project(&[("lib.js", "export default function greet(name) { return \"hi \" + name; }\n"), ("app.js", "import greet from \"./lib.js\";\nconsole.log(greet(\"world\"));\n")], &[("lib.js", "function greet(name) { return \"hi \" + name; }\n")]);
        assert_eq!(find(&dir, &["lib.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), was.clone())]);
        // An entry taken out of `module.exports`, and still there.
        let cjs_app = "const { greet } = require(\"./lib.js\");\nconsole.log(greet(\"world\"));\n";
        let dir = project(&[("lib.js", "function greet(name) { return \"hi \" + name; }\nmodule.exports = { greet };\n"), ("app.js", cjs_app)], &[("lib.js", "function greet(name) { return \"hi \" + name; }\nmodule.exports = {};\n")]);
        assert_eq!(find(&dir, &["lib.js"]), [("app.js".to_owned(), 1, "greet".to_owned(), was.clone())]);
        let dir = project(&[("lib.js", "function greet(name) { return \"hi \" + name; }\nmodule.exports = { greet };\n"), ("app.js", cjs_app)], &[("lib.js", "function greet(name) { return \"hi2 \" + name; }\nmodule.exports = { greet };\n")]);
        assert!(find(&dir, &["lib.js"]).is_empty());
        // A type exported no more.
        let dir = project(&[("lib.ts", "export interface Page { title: string }\n"), ("app.ts", "import type { Page } from \"./lib\";\nconst p: Page = { title: \"x\" };\nconsole.log(p);\n")], &[("lib.ts", "interface Page { title: string }\n")]);
        assert_eq!(find(&dir, &["lib.ts"]), [("app.ts".to_owned(), 1, "Page".to_owned(), "exported by lib.ts:1; still declared there, no longer exported".to_owned())]);
    }

    #[test]
    fn a_php_use_taken_away_is_lost_at_its_first_use() {
        let tag = "<?php\nnamespace App\\Util;\nclass Tag {\n    public const VALUE = \"ok\";\n}\n";
        let was = "imported here; its `use` line is gone".to_owned();
        let forms = [
            "class Consumer { public function get(): string { return Tag::VALUE; } }",
            "class Consumer { public function make(): Tag { return new Tag(); } }",
            "class Consumer { public function get(Tag $t): string { return Tag::VALUE; } }",
            "class Consumer { public function get(): void { try { x(); } catch (Tag $e) {} } }",
            "class Consumer { public function get(object $t): bool { return $t instanceof Tag; } }",
            "class Consumer extends Tag {}",
            "class Consumer implements Tag {}",
        ];
        for form in forms {
            let consumer = format!("<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\n{form}\n");
            let now = consumer.replace("use App\\Util\\Tag;\n", "");
            let dir = project(&[("Tag.php", tag), ("Consumer.php", &consumer)], &[("Consumer.php", &now)]);
            assert_eq!(find(&dir, &["Consumer.php"]), [("Consumer.php".to_owned(), 3, "Tag".to_owned(), was.clone())], "{form}");
        }
        // An attribute is a use as a class too.
        let consumer = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\n#[Tag]\nclass Consumer {}\n";
        let dir = project(&[("Tag.php", tag), ("Consumer.php", consumer)], &[("Consumer.php", "<?php\nnamespace App\\Work;\n#[Tag]\nclass Consumer {}\n")]);
        assert_eq!(find(&dir, &["Consumer.php"]), [("Consumer.php".to_owned(), 3, "Tag".to_owned(), was.clone())]);
        // A class of that name in its own space: the short name stands for it now.
        let consumer = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\nclass Consumer { public function get(): string { return Tag::VALUE; } }\n";
        let dir = project(&[("Tag.php", tag), ("Other.php", "<?php\nnamespace App\\Work;\nclass Tag {\n    public const VALUE = \"own\";\n}\n"), ("Consumer.php", consumer)], &[("Consumer.php", &consumer.replace("use App\\Util\\Tag;\n", ""))]);
        assert!(find(&dir, &["Consumer.php"]).is_empty(), "{:?}", find(&dir, &["Consumer.php"]));
        // Another `use` still gives it, by a group or by an alias of its own name.
        let grouped = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\nuse App\\Util\\{Tag};\nclass Consumer { public function get(): string { return Tag::VALUE; } }\n";
        let dir = project(&[("Tag.php", tag), ("Consumer.php", grouped)], &[("Consumer.php", &grouped.replace("use App\\Util\\Tag;\n", ""))]);
        assert!(find(&dir, &["Consumer.php"]).is_empty());
        let aliased = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\nclass Consumer { public function get(): string { return Tag::VALUE; } }\n";
        let dir = project(&[("Tag.php", tag), ("Consumer.php", aliased)], &[("Consumer.php", &aliased.replace("use App\\Util\\Tag;\n", "use App\\Util\\Tag as Tag;\n"))]);
        assert!(find(&dir, &["Consumer.php"]).is_empty());
        // Written in full, or only as a variable: silence.
        let full = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\nclass Consumer { public function get(): string { return \\App\\Util\\Tag::VALUE; } }\n";
        let dir = project(&[("Tag.php", tag), ("Consumer.php", full)], &[("Consumer.php", &full.replace("use App\\Util\\Tag;\n", ""))]);
        assert!(find(&dir, &["Consumer.php"]).is_empty(), "{:?}", find(&dir, &["Consumer.php"]));
        let variable = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\nclass Consumer { public function get(): string { $Tag = \"x\"; return $Tag; } }\n";
        let dir = project(&[("Tag.php", tag), ("Consumer.php", variable)], &[("Consumer.php", &variable.replace("use App\\Util\\Tag;\n", ""))]);
        assert!(find(&dir, &["Consumer.php"]).is_empty());
        // A trait taken in the class by the bare name, its `use` line at the top gone.
        let tr = "<?php\nnamespace App\\Util;\ntrait Tag {\n    public function hi() { return 1; }\n}\n";
        let consumer = "<?php\nnamespace App\\Work;\nuse App\\Util\\Tag;\nclass Consumer {\n    use Tag;\n}\n";
        let dir = project(&[("Tag.php", tr), ("Consumer.php", consumer)], &[("Consumer.php", &consumer.replace("use App\\Util\\Tag;\n", ""))]);
        assert_eq!(find(&dir, &["Consumer.php"]), [("Consumer.php".to_owned(), 4, "Tag".to_owned(), was.clone())], "{:?}", find(&dir, &["Consumer.php"]));
    }
}





