//! Functions and constants that several files declare the same at their top:
//! they move together to one file, and the others take them from it.
use crate::call::above;
use crate::place::{self, Home};
use crate::project::{free, words, Meaning, Project};
use crate::view::{bound, line_end, line_start, slice};
use crate::{gather, Edit};
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role};
use std::collections::HashSet;

pub struct Decl<'a> {
    pub name: &'a str,
    /// Its lines, with the comment above them.
    pub lines: (usize, usize),
    pub start: usize,
    pub node: NodeId,
}

pub fn plan(project: &Project, places: &[(&Text, (u32, u32))]) -> Result<gather::Gathered, String> {
    // The one that says most of itself is the one that stays.
    let mut places = places.to_vec();
    let said_of = |p: &(&Text, (u32, u32))| declared(p.0, p.1).map_or(0, |all| all.iter().map(|d| d.start - d.lines.0).sum::<usize>());
    if let Some(i) = (0..places.len()).max_by_key(|i| (said_of(&places[*i]), std::cmp::Reverse(*i))) {
        places.swap(0, i);
    }
    let places = &places[..];
    let base = places[0].0;
    let lang = base.tree.lang;
    let mut paths: Vec<&str> = places.iter().map(|p| p.0.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.len() < places.len() {
        return Err("two places are in one file".into());
    }
    if !place::shares(lang) {
        return Err("files of this language do not take from one another here".into());
    }
    let all: Vec<Vec<Decl>> = places.iter().map(|(t, l)| declared(t, *l)).collect::<Option<_>>().ok_or("they are not declarations at the top of their files")?;
    let same = |d: &Decl, i: usize| all[i].iter().any(|o| o.name == d.name && said(places[i].0, o) == said(base, d));
    let mut moved: Vec<&Decl> = all[0].iter().filter(|d| (1..places.len()).all(|i| same(d, i))).collect();
    moved.retain(|d| fixed(base, d.node) && places.iter().all(|(t, _)| once(t, d.name)));
    // What stays cannot be used by what goes, unless all of them have it.
    let needs = |d: &Decl| free(base, &[d.node], &bound(base, &[d.node]));
    loop {
        let names: HashSet<&str> = moved.iter().map(|d| d.name).collect();
        let before = moved.len();
        moved.retain(|d| needs(d).iter().all(|n| {
            names.contains(n.as_str()) || project.meaning(&base.path, n) != Meaning::Of(base.path.clone(), n.clone())
                || places[1..].iter().all(|(t, _)| crate::carry::same(project, base, t, n))
        }));
        if moved.len() == before { break; }
    }
    if moved.is_empty() {
        return Err("what they declare depends on the rest of each file".into());
    }
    if lang == Lang::Python && moved.iter().any(|d| d.name.starts_with('_')) {
        return Err("it is private to its file".into());
    }
    let names: Vec<&str> = moved.iter().map(|d| d.name).collect();
    let mut outside: HashSet<String> = moved.iter().flat_map(|d| needs(d)).collect();
    outside.retain(|n| !names.contains(&n.as_str()));
    let one: HashSet<String> = outside.clone();
    for (t, _) in &places[1..] {
        crate::call::same_meanings(project, base, t, &one)?;
    }
    // One of them may already give it to others.
    let taken: Vec<&Text> = places.iter().map(|p| p.0).filter(|t| names.iter().any(|n| !project.links().users(&t.path, n).is_empty())).collect();
    if taken.len() > 1 {
        return Err("other files take it from each of them".into());
    }
    let texts: Vec<&Text> = places.iter().map(|p| p.0).collect();
    // Those that only the others of the list need stay private.
    let wanted = |from: &dyn Fn(&Text) -> bool| -> HashSet<String> {
        let read = |t: &Text, own: &[Decl]| {
            let gone: HashSet<NodeId> = own.iter().filter(|d| names.contains(&d.name)).map(|d| d.node).collect();
            t.tree.children(0).filter(|c| !gone.contains(c)).flat_map(|c| words(slice(t, c))).map(str::to_owned).collect::<HashSet<String>>()
        };
        let all: Vec<HashSet<String>> = places.iter().zip(&all).filter(|(p, _)| from(p.0)).map(|(p, own)| read(p.0, own)).collect();
        names.iter().filter(|n| all.iter().any(|w| w.contains(**n))).map(|n| (*n).to_owned()).collect()
    };
    let everyone = wanted(&|_| true);
    if everyone.is_empty() {
        return Err("nothing uses what they declare".into());
    }
    let code = gather::single(joined(base, &moved, &everyone));
    if code.lines().any(|l| l.starts_with("# %%")) {
        return Err("it is told in a cell of a notebook".into());
    }
    let first = moved.iter().find(|d| function(base, d.node)).unwrap_or(&moved[0]).name;
    let home = match taken.first() {
        Some(t) => {
            if project.chosen.borrow().as_ref().and_then(|c| c.home.as_ref()).is_some_and(|h| *h != t.path) {
                return Err(format!("{} has them already, and others take them from there", t.path));
            }
            for u in texts.iter().filter(|u| u.path != t.path) {
                place::named(project, t, u)?;
                if place::heavy(project, &t.path, &[&u.path]) {
                    return Err(format!("{} loads much that {} has no use for", t.path, u.path));
                }
                if project.loads(&t.path, &u.path) {
                    return Err("the files would import each other".into());
                }
            }
            Home { path: t.path.clone(), fresh: None, takes: Vec::new(), score: 0.0, module: String::new(), carried: Vec::new() }
        }
        None => place::choose(project, &texts, base, &outside, &code, first)?,
    };
    let from: Vec<(&Text, Vec<(usize, usize)>)> = places.iter().zip(&all).map(|(p, own)| (p.0, own.iter().filter(|d| names.contains(&d.name)).map(|d| d.lines).collect())).collect();
    let (needs, mut edits) = crate::carry::leave(project, &home, base, &from)?;
    if texts.iter().all(|t| t.path != home.path) {
        edits.extend(gather::put(project, &home, base, &(needs + &code))?);
    }
    for (i, (t, _)) in places.iter().enumerate() {
        for d in all[i].iter().filter(|d| names.contains(&d.name)) {
            if t.path == home.path {
                if lang != Lang::Python && !exported(t, d) && wanted(&|u| u.path != home.path).contains(d.name) {
                    edits.push(Edit { path: t.path.clone(), start: d.start, end: d.start, text: "export ".into() });
                }
                continue;
            }
            edits.push(Edit { path: t.path.clone(), start: d.lines.0, end: d.lines.1, text: String::new() });
            edits.push(gather::taken(project, &home, base, t, d.name)?);
        }
    }
    // The same number twice may mean nothing: a file for it alone is a choice.
    let bare = home.fresh.is_some() && moved.iter().filter(|d| everyone.contains(d.name)).all(|d| base.tree.child(d.node, Role::Value).is_some_and(|v| base.tree.node(v).kind == Kind::Literal));
    let doubt = bare.then(|| "a file for one value, that may be the same by chance".to_owned());
    let doubt = doubt.or_else(|| names.iter().find(|n| everyone.contains(**n) && crate::name::thin(n)).map(|n| format!("`{n}` says too little for a name that several files take")));
    let list = if names.len() > 3 { format!("{} and {} more", names[..2].join(", "), names.len() - 2) } else { names.join(", ") };
    let how = format!("{list}: written once, in {}, for {} file{}", home.path, places.len(), if places.len() == 1 { "" } else { "s" });
    Ok(gather::Gathered { edits, how, name: first.to_owned(), path: home.path, left: Vec::new(), doubt, open: None })
}

/// What these lines declare, when they are at the top of the file.
pub fn declared(text: &Text, lines: (u32, u32)) -> Option<Vec<Decl<'_>>> {
    let nodes = text.statements(lines)?;
    let tree = &text.tree;
    if nodes.iter().any(|n| text.parents[*n as usize] != 0) {
        return None;
    }
    let source = &text.source;
    Some(nodes.into_iter().filter_map(|node| {
        let n = tree.node(node);
        let name = match n.kind {
            Kind::Function => tree.name(node),
            Kind::Let | Kind::Assign if n.op == Op::None => {
                let mut targets = tree.with_role(node, Role::Target);
                targets.next().filter(|t| tree.node(*t).kind == Kind::Name).map(|t| tree.name(t)).filter(|_| targets.next().is_none())?
            }
            _ => return None,
        };
        let start = line_start(source, n.start as usize);
        let end = line_end(source, n.end as usize);
        let alone = tree.children(0).filter(|c| *c != node).all(|c| tree.node(c).end as usize <= start || tree.node(c).start as usize >= end);
        (alone && !name.is_empty() && !source[start..].starts_with([' ', '\t'])).then(|| Decl { name, lines: (above(source, start), end), start, node })
    }).collect())
}

/// Its words and signs, whoever exports it.
pub fn said(text: &Text, d: &Decl) -> String {
    let code = text.source[d.start..d.lines.1].trim();
    code.strip_prefix("export ").unwrap_or(code).trim_end_matches(';').split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn exported(text: &Text, d: &Decl) -> bool {
    text.source[d.start..].starts_with("export ")
}

fn function(text: &Text, node: NodeId) -> bool {
    let tree = &text.tree;
    tree.node(node).kind == Kind::Function || tree.child(node, Role::Value).is_some_and(|v| tree.node(v).kind == Kind::Function)
}

/// A function, or a value whose making does nothing else.
pub fn harmless(text: &Text, node: NodeId) -> bool {
    let tree = &text.tree;
    if function(text, node) {
        return !tree.subtree(node).any(|n| tree.node(n).kind == Kind::Unread);
    }
    let Some(value) = tree.child(node, Role::Value) else { return false };
    let plain = tree.subtree(value).all(|n| match tree.node(n).kind {
        Kind::Call => tree.child(n, Role::Callee).is_some_and(|c| MADE.contains(&slice(text, c)) || FROZEN.contains(&slice(text, c))),
        Kind::Literal | Kind::List | Kind::Map | Kind::Entry | Kind::Name | Kind::Member | Kind::Binary | Kind::Unary | Kind::Tuple | Kind::Template | Kind::Spread | Kind::Composite => true,
        _ => false,
    });
    plain && !words(slice(text, value)).any(|w| matches!(w, "process" | "environ" | "await")) && sci_uast::tied(tree.lang, slice(text, value)).is_none()
}

const FROZEN: &[&str] = &["Object.freeze", "frozenset", "re.compile"];
const MADE: &[&str] = &["Set", "Map", "WeakSet", "WeakMap", "RegExp", "set", "dict", "list", "OrderedDict", "defaultdict", "deque", "Counter"];
/// What only reads a list, a table or a set.
const READS: &[&str] = &[
    "get", "has", "includes", "indexOf", "lastIndexOf", "join", "map", "filter", "some", "every", "find", "findIndex", "flatMap", "reduce", "slice", "concat",
    "forEach", "keys", "values", "entries", "items", "length", "size", "at", "test", "count", "index", "copy", "union", "intersection", "difference",
    "issubset", "issuperset", "isdisjoint",
];

/// A function, or a value that is the same wherever and whenever it is made:
/// what can change is one only if all that is done with it is to read it. Two
/// files that fill a table of their own have two, whatever it starts with.
pub fn fixed(text: &Text, node: NodeId) -> bool {
    if !harmless(text, node) {
        return false;
    }
    let tree = &text.tree;
    let Some(value) = tree.child(node, Role::Value).filter(|_| !function(text, node)) else { return true };
    let frozen = |n: NodeId| tree.node(n).kind == Kind::Call && tree.child(n, Role::Callee).is_some_and(|c| FROZEN.contains(&slice(text, c)));
    let holds = |n: NodeId| matches!(tree.node(n).kind, Kind::List | Kind::Map | Kind::Composite) || tree.node(n).kind == Kind::Call && !frozen(n)
        // `/a/g` remembers where it stopped.
        || tree.node(n).op == Op::Regex && slice(text, n).rsplit('/').next().is_some_and(|f| f.contains(['g', 'y']));
    if frozen(value) || !tree.subtree(value).any(holds) {
        return true;
    }
    let name = tree.child(node, Role::Target).map_or("", |t| tree.name(t));
    if tree.lang != Lang::Python && text.source.lines().any(|l| l.contains("export") && words(l).any(|w| w == name)) {
        return false;
    }
    let read = |id: NodeId| {
        let (n, above) = (tree.node(id), text.parents[id as usize]);
        let up = tree.node(above);
        match up.kind {
            Kind::Member => n.role == Role::Object && up.role != Role::Target && READS.contains(&tree.name(above)),
            Kind::Index => n.role == Role::Object && up.role != Role::Target && matches!(tree.node(text.parents[above as usize]).kind, Kind::Call | Kind::Binary | Kind::Return | Kind::Let | Kind::Assign | Kind::If | Kind::Template),
            Kind::Loop => n.role == Role::Iter,
            Kind::Binary | Kind::Spread => true,
            _ => false,
        }
    };
    let own = tree.child(node, Role::Target);
    (0..tree.nodes.len() as NodeId).filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name && Some(*id) != own).all(read)
}

/// Is it set nowhere but where it is declared?
pub fn once(text: &Text, name: &str) -> bool {
    let tree = &text.tree;
    (0..tree.nodes.len() as NodeId).filter(|id| {
        let n = tree.node(*id);
        n.kind == Kind::Function && text.parents[*id as usize] == 0 && tree.name(*id) == name
            || n.kind == Kind::Unary && matches!(slice(text, *id).trim_matches(|c| c == '+' || c == '-'), w if w == name && slice(text, *id).len() > name.len() + 1)
            || matches!(n.kind, Kind::Let | Kind::Assign) && tree.with_role(*id, Role::Target).any(|t| tree.node(t).kind == Kind::Name && tree.name(t) == name)
    }).count() == 1
}

/// The code of all of them, given to other files, spaced as it was.
pub fn joined(text: &Text, list: &[&Decl], wanted: &HashSet<String>) -> String {
    let source = &text.source;
    let mut out = String::new();
    let mut last: Option<usize> = None;
    for d in list {
        if let Some(end) = last {
            let gap = &source[end..d.lines.0];
            out += if gap.trim().is_empty() { gap } else { "\n" };
        }
        out += &source[d.lines.0..d.start];
        if text.tree.lang != Lang::Python && !exported(text, d) && wanted.contains(d.name) {
            out += "export ";
        }
        out += &source[d.start..d.lines.1];
        last = Some(d.lines.1);
    }
    if out.ends_with('\n') { out } else { out + "\n" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sci_engine::Engine;
    use std::rc::Rc;

    fn planned(files: &[(&str, &str)], places: &[(&str, (u32, u32))]) -> Result<gather::Gathered, String> {
        let dir = tempfile::tempdir().unwrap();
        for (path, source) in files {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, source).unwrap();
        }
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let project = Project::new(&engine, &state);
        let owners: Vec<Rc<Option<Text>>> = places.iter().map(|(path, _)| project.text(path)).collect();
        let places: Vec<(&Text, (u32, u32))> = places.iter().zip(&owners).map(|((_, lines), owner)| (owner.as_ref().as_ref().unwrap(), *lines)).collect();
        plan(&project, &places)
    }

    /// Two blocks of one function, in one file: said as it is, not as
    /// "not in a function". The same blocks in two files, inside functions,
    /// are not declarations at the top either; at the top of two files,
    /// neither guard stops them.
    #[test]
    fn the_reason_said_is_the_real_one() {
        let one = "import time\n_cache = {\"root\": None}\nclass L:\n    def __enter__(self): return self\n    def __exit__(self, *a): return False\n_cache_lock = L(); _scan_lock = L()\ndef _uncached(root): return []\ndef scan_library(root, use_cache=False):\n    if use_cache:\n        with _cache_lock:\n            if _cache[\"root\"] == root:\n                return list(_cache[\"root\"])\n    with _scan_lock:\n        with _cache_lock:\n            if _cache[\"root\"] == root:\n                return list(_cache[\"root\"])\n        books = _uncached(root)\n    return books\n";
        let why = planned(&[("m.py", one)], &[("m.py", (10, 12)), ("m.py", (14, 16))]).err().unwrap();
        assert_eq!(why, "two places are in one file", "{why}");
        let each = |name: &str| format!("class L:\n    def __enter__(self): return self\n    def __exit__(self, *a): return False\nlock = L()\ndef {name}(root):\n    if root:\n        with lock:\n            if root:\n                return []\n    return []\n");
        let (a, b) = (each("scan_a"), each("scan_b"));
        let why = planned(&[("a.py", &a), ("b.py", &b)], &[("a.py", (7, 9)), ("b.py", (7, 9))]).err().unwrap();
        assert_eq!(why, "they are not declarations at the top of their files", "{why}");
        let top = "LIMIT = 3\n\n\ndef helper(x):\n    return x + LIMIT\n\n\nprint(helper(1))\n";
        if let Err(why) = planned(&[("a.py", top), ("b.py", top)], &[("a.py", (1, 8)), ("b.py", (1, 8))]) {
            assert_ne!(why, "two places are in one file");
            assert_ne!(why, "they are not declarations at the top of their files");
            assert_ne!(why, "it is not in a function");
        }
    }

    /// Two places in one file of a language whose files take nothing from one
    /// another: the file is the reason, not the language.
    #[test]
    fn one_file_is_said_before_the_language() {
        let c = "void handle(int which) {\n    if (which) {\n        err(\"a\");\n    } else {\n        err(\"b\");\n    }\n}\n";
        let why = planned(&[("cmd.c", c)], &[("cmd.c", (2, 4)), ("cmd.c", (4, 6))]).err().unwrap();
        assert_eq!(why, "two places are in one file", "{why}");
        let why = planned(&[("a.c", c), ("b.c", c)], &[("a.c", (2, 4)), ("b.c", (2, 4))]).err().unwrap();
        assert_eq!(why, "files of this language do not take from one another here", "{why}");
    }
}
