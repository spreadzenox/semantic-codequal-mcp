//! Before a name leaves a file: does something still ask the file for it? An
//! import of the name is followed when the code moves; `module.name`, a name in a
//! text or a call that nobody can follow is not.
use crate::place;
use crate::project::{words, Meaning, Project};
use crate::view::slice;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role};
use std::collections::HashSet;
use std::rc::Rc;

/// What the top of a file declares or imports.
fn declared(text: &Text) -> HashSet<&str> {
    let tree = &text.tree;
    tree.tops().into_iter().flat_map(|id| match tree.node(id).kind {
        Kind::Import => words(slice(text, id)).collect(),
        Kind::Let | Kind::Assign => tree.with_role(id, Role::Target).flat_map(|t| words(slice(text, t))).collect(),
        _ => vec![tree.name(id)],
    }).filter(|n| !n.is_empty()).collect()
}

/// A name that a file loses, and who still asks for it.
pub fn gone(project: &Project, files: &[(Rc<Option<Text>>, Text)]) -> Option<String> {
    for (old, new) in files {
        let Some(old) = (**old).as_ref().filter(|t| place::shares(t.tree.lang)) else { continue };
        let left = declared(new);
        let mut lost: Vec<&str> = old.tree.tops().into_iter()
            .filter(|id| old.tree.node(*id).kind != Kind::Import)
            .flat_map(|id| if matches!(old.tree.node(id).kind, Kind::Let | Kind::Assign) { old.tree.with_role(id, Role::Target).map(|t| old.tree.name(t)).collect() } else { vec![old.tree.name(id)] })
            .filter(|n| !n.is_empty() && !left.contains(n) && given(old, n)).collect();
        lost.sort_unstable();
        lost.dedup();
        for name in lost {
            for path in project.holding(name).filter(|p| *p != old.path) {
                let edited = files.iter().find(|f| f.1.path == path).map(|f| &f.1);
                let kept = project.text(path);
                let Some(text) = edited.or((*kept).as_ref()) else { continue };
                if text.tree.lang.family() == old.tree.lang.family() && asks(project, text, old, name, edited.is_some()) {
                    return Some(format!("{path} asks {} for `{name}`", old.path));
                }
            }
        }
        // What the code that went elsewhere reads there from now on: a test that
        // replaces it in this file would no longer reach that code.
        let mut read: Vec<&str> = declared(old).into_iter().filter(|n| {
            let there = uses(new, n);
            uses(old, n) > there && (there == 0 || files.iter().any(|f| f.1.path != old.path && uses(&f.1, n) > 0))
        }).collect();
        read.sort_unstable();
        let has = |t: &Text, name: &str| t.tree.functions().any(|f| t.tree.name(f) == name);
        for name in old.tree.tops().into_iter().map(|id| old.tree.name(id)).filter(|n| has(old, n) && !has(new, n)) {
            if let Some(path) = project.holding(name).find(|p| (*project.text(p)).as_ref().is_some_and(|t| stored(t, name))) {
                return Some(format!("{path} writes where `{name}` is, to find it again"));
            }
        }
        for name in read {
            let mut paths = project.holding(name).filter(|p| *p != old.path);
            if let Some(path) = paths.find(|p| (*project.text(p)).as_ref().is_some_and(|t| t.tree.lang.family() == old.tree.lang.family() && replaces(project, t, old, name))) {
                return Some(format!("{path} replaces `{name}` in {}", old.path));
            }
            // A constant of each: read in the file kept, it is what that one is set to.
            let own = old.tree.tops().into_iter().any(|id| matches!(old.tree.node(id).kind, Kind::Let | Kind::Assign) && old.tree.with_role(id, Role::Target).any(|t| old.tree.name(t) == name));
            if let Some(path) = project.holding(name).filter(|_| own).find(|p| (*project.text(p)).as_ref().is_some_and(|t| t.tree.lang.family() == old.tree.lang.family() && set(t, name))) {
                return Some(format!("{path} sets `{name}` of one of these files"));
            }
        }
    }
    None
}

/// How often the code reads the name, imports not counted.
fn uses(text: &Text, name: &str) -> usize {
    let tree = &text.tree;
    let imports: Vec<_> = tree.tops().into_iter().filter(|id| tree.node(*id).kind == Kind::Import).map(|id| id..id + tree.node(id).size).collect();
    (0..tree.nodes.len() as NodeId).filter(|id| tree.node(*id).kind == Kind::Name && tree.node(*id).role != Role::Target && tree.name(*id) == name && !imports.iter().any(|i| i.contains(id))).count()
}

/// How the others call a file.
fn called(from: &Text) -> &str {
    let stem = from.path.rsplit('/').next().unwrap_or(&from.path);
    stem.split('.').next().filter(|s| !matches!(*s, "__init__" | "index")).unwrap_or_else(|| crate::project::directory(&from.path).rsplit('/').next().unwrap_or(""))
}

/// `patch("shop.b.now")`, `patch.object(b, "now")`, `b.LIMIT = 3`.
fn replaces(project: &Project, text: &Text, from: &Text, name: &str) -> bool {
    let tree = &text.tree;
    let stem = called(from);
    let is = |known: Meaning| matches!(known, Meaning::Of(file, _) if file == from.path);
    let dotted = format!("{stem}.{name}");
    let whole = |s: &str| s.match_indices(&dotted).any(|(i, _)| {
        (i == 0 || s[..i].ends_with(['.', '/'])) && (s.len() == i + dotted.len() || s[i + dotted.len()..].starts_with('.'))
    });
    (0..tree.nodes.len() as NodeId).any(|id| {
        let n = tree.node(id);
        let known = |o: NodeId| tree.name(o).rsplit(['.', '/']).next() == Some(stem) || is(project.meaning(&text.path, tree.name(o)));
        match n.kind {
            Kind::Literal if n.op == Op::Str => {
                let said = tree.name(id).trim_matches(['"', '\'', '`']);
                let up = text.parents[id as usize];
                said == name && n.role == Role::Arg && tree.with_role(up, Role::Arg).next().is_some_and(|o| o != id && known(o)) || said.contains(&dotted) && whole(said)
            }
            Kind::Member => n.role == Role::Target && tree.name(id) == name && tree.child(id, Role::Object).is_some_and(known),
            _ => false,
        }
    })
}

/// `b.LIMIT = 3`, `patch("shop.b.LIMIT")`.
fn set(text: &Text, name: &str) -> bool {
    let tree = &text.tree;
    (0..tree.nodes.len() as NodeId).any(|id| match tree.node(id).kind {
        Kind::Member => tree.node(id).role == Role::Target && tree.name(id) == name && tree.child(id, Role::Object).is_some_and(|o| tree.node(o).kind == Kind::Name && !matches!(tree.name(o), "self" | "cls" | "this")),
        Kind::Literal if tree.node(id).op == Op::Str => tree.name(id).trim_matches(['"', '\'', '`']).strip_suffix(name).is_some_and(|s| s.ends_with('.')),
        _ => false,
    })
}

/// `pickle.dumps(load)`: what is written is the module and the name.
fn stored(text: &Text, name: &str) -> bool {
    let tree = &text.tree;
    text.tree.lang == Lang::Python && text.source.contains("dump") && (0..tree.nodes.len() as NodeId).any(|id| {
        tree.node(id).kind == Kind::Call
            && tree.child(id, Role::Callee).and_then(|c| tree.child(c, Role::Object)).is_some_and(|o| matches!(tree.name(o), "pickle" | "cloudpickle" | "dill" | "joblib"))
            && tree.with_role(id, Role::Arg).any(|a| matches!(tree.node(a).kind, Kind::Name | Kind::Member) && tree.name(a) == name)
    })
}

/// Can another file have it?
fn given(text: &Text, name: &str) -> bool {
    text.tree.lang == Lang::Python || text.source.lines().any(|l| l.contains("export") && words(l).any(|w| w == name))
        || text.source.split("export").skip(1).any(|e| e.trim_start().starts_with('{') && words(e.split('}').next().unwrap_or("")).any(|w| w == name))
        || text.source.split("module.exports").skip(1).any(|e| words(e.split('}').next().unwrap_or("")).any(|w| w == name))
}

fn asks(project: &Project, text: &Text, from: &Text, name: &str, edited: bool) -> bool {
    let tree = &text.tree;
    let stem = called(from);
    let is = |known: &Meaning| matches!(known, Meaning::Of(file, _) if *file == from.path);
    if project.unit(&text.path).is_some_and(|u| u.stars.iter().any(|m| project.file_of(&text.path, m) == Some(from.path.as_str()))) {
        return true;
    }
    // `from b import load`, that nobody followed.
    let taken = |id: &NodeId| tree.node(*id).kind == Kind::Import && project.file_of(&text.path, tree.name(*id)) == Some(from.path.as_str())
        && tree.children(*id).any(|c| tree.node(c).kind == Kind::ImportName && tree.name(c) == name);
    // `jest.mock('./b')`: who takes it from another file now has the real one.
    let mocked = |id: NodeId| tree.node(id).kind == Kind::Call
        && tree.child(id, Role::Callee).is_some_and(|c| matches!(tree.name(c).rsplit('.').next(), Some("mock" | "doMock" | "unstable_mockModule")))
        && tree.with_role(id, Role::Arg).next().is_some_and(|a| project.file_of(&text.path, tree.name(a)) == Some(from.path.as_str()));
    if (0..tree.nodes.len() as NodeId).any(|id| taken(&id) || from.tree.lang != Lang::Python && mocked(id)) {
        return true;
    }
    // `getattr(y, "load")`, however it is read.
    let quoted = ['"', '\''].iter().any(|q| text.source.contains(&format!("{q}{name}{q}")));
    if quoted && declared(text).iter().any(|w| *w == stem || is(&project.meaning(&text.path, w))) {
        return true;
    }
    let dotted = format!("{stem}.{name}");
    let mut open = false;
    for id in 0..tree.nodes.len() as NodeId {
        let n = tree.node(id);
        match n.kind {
            // `patch("y.load")`
            Kind::Literal if n.op == Op::Str && tree.name(id).trim_matches(['"', '\'', '`']).ends_with(&dotted) => return true,
            Kind::Member if tree.name(id) == name => {
                let Some(object) = tree.child(id, Role::Object) else { continue };
                if tree.name(object).rsplit(['.', '/']).next() == Some(stem) { return true; }
                match project.meaning(&text.path, tree.name(object)) {
                    known if is(&known) => return true,
                    // `json.load`, another module of the project.
                    Meaning::Of(file, what) if tree.node(object).kind == Kind::Name && (what.is_empty() || what == "*") && file != text.path => {}
                    _ => open |= n.role == Role::Callee,
                }
            }
            Kind::Name if tree.name(id) == name && n.role == Role::Callee && !edited => {
                open |= !matches!(project.meaning(&text.path, name), Meaning::Of(..));
            }
            _ => {}
        }
    }
    open && project.callers(from.tree.lang, &from.path, name).contains(&text.path)
}
