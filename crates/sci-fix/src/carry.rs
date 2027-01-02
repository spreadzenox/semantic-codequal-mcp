//! What a function needs of its own file goes with it, when every file that has
//! the function has that too; and what only the code that went away needed goes
//! with it.
use crate::decls::{declared, exported, fixed, harmless, joined, once, said, Decl};
use crate::place::{self, Home};
use crate::project::{free, words, Meaning, Project};
use crate::view::bound;
use crate::{gather, Edit};
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Role};
use std::collections::HashSet;

/// Everything a file declares at its top.
fn all(text: &Text) -> Vec<Decl<'_>> {
    declared(text, (1, text.source.lines().count() as u32)).unwrap_or_default()
}

/// What these names of the file stand for, with all that it needs there, and the
/// names it takes from elsewhere. Nothing when one of them can change.
pub fn needed(project: &Project, text: &Text, names: &[String]) -> Option<(Vec<String>, HashSet<String>)> {
    let all = all(text);
    let (mut found, mut outside) = (Vec::new(), HashSet::new());
    let mut left: Vec<String> = names.to_vec();
    while let Some(name) = left.pop() {
        if found.contains(&name) {
            continue;
        }
        let d = all.iter().find(|d| d.name == name).filter(|d| fixed(text, d.node) && once(text, d.name))?;
        for n in free(text, &[d.node], &bound(text, &[d.node])) {
            if n != name && project.meaning(&text.path, &n) == Meaning::Of(text.path.clone(), n.clone()) {
                left.push(n);
            } else if n != name {
                outside.insert(n);
            }
        }
        found.push(name);
    }
    Some((all.iter().filter(|d| found.iter().any(|f| f == d.name)).map(|d| d.name.to_owned()).collect(), outside))
}

/// A name that both files declare in the same words, for the same things.
pub fn same(project: &Project, a: &Text, b: &Text, name: &str) -> bool {
    if !place::shares(a.tree.lang) || a.tree.lang.family() != b.tree.lang.family() {
        return false;
    }
    let Some((names, outside)) = needed(project, a, &[name.to_owned()]) else { return false };
    let (ours, theirs) = (all(a), all(b));
    ours.iter().filter(|d| names.iter().any(|n| n == d.name)).all(|d| theirs.iter().any(|o| o.name == d.name && said(b, o) == said(a, d) && fixed(b, o.node) && once(b, o.name)))
        && outside.iter().all(|n| match project.meaning(&a.path, n) {
            Meaning::Unknown => false,
            known => known == project.meaning(&b.path, n),
        })
}

/// Is the name used in the file, outside of these bytes?
fn used(text: &Text, name: &str, gone: &[(usize, usize)]) -> bool {
    let tree = &text.tree;
    (0..tree.nodes.len() as NodeId).any(|id| {
        let n = tree.node(id);
        let said = tree.name(id);
        let is = if n.kind == Kind::Literal { said == name } else { said.contains(name) && words(said).any(|w| w == name) };
        is && !gone.iter().any(|(from, to)| (*from..*to).contains(&(n.start as usize)))
    })
}

/// What goes to `home` with the code, and what that changes in the files it
/// comes from. `gone`: the bytes of each that the correction takes away.
pub fn leave(project: &Project, home: &Home, from: &Text, users: &[(&Text, Vec<(usize, usize)>)]) -> Result<(String, Vec<Edit>), String> {
    if home.carried.is_empty() {
        return Ok(Default::default());
    }
    let (mut wanted, mut edits) = (HashSet::new(), Vec::new());
    for (text, gone) in users {
        let own: Vec<Decl> = all(text).into_iter().filter(|d| home.carried.iter().any(|c| c == d.name)).collect();
        if let Some(d) = own.iter().find(|d| exported(text, d) || !project.links().users(&text.path, d.name).is_empty()) {
            return Err(format!("other files take `{}` from {}", d.name, text.path));
        }
        let gone: Vec<(usize, usize)> = gone.iter().copied().chain(own.iter().map(|d| d.lines)).collect();
        for d in &own {
            edits.push(Edit { path: text.path.clone(), start: d.lines.0, end: d.lines.1, text: String::new() });
            if used(text, d.name, &gone) {
                if from.tree.lang == Lang::Python && d.name.starts_with('_') {
                    return Err(format!("`{}` is private to {}, and another file would take it", d.name, text.path));
                }
                wanted.insert(d.name.to_owned());
                edits.push(gather::taken(project, home, from, text, d.name)?);
            }
        }
    }
    let all = all(from);
    let list: Vec<&Decl> = all.iter().filter(|d| home.carried.iter().any(|c| c == d.name)).collect();
    let gap = if from.tree.lang == Lang::Python { "\n\n" } else { "\n" };
    Ok((joined(from, &list, &wanted) + gap, edits))
}

/// The source without what is private to the file, was used in `old` and is not
/// any more.
pub fn idle(project: &Project, old: &Text, new: &Text) -> Option<String> {
    let before = all(old);
    let taken = |name: &str| new.tree.lang == Lang::Python && project.holding(name).any(|p| p != new.path && project.meaning(p, name) != Meaning::Of(p.to_owned(), name.to_owned()));
    let lost = |text: &Text, d: &Decl| {
        let marked = text.tree.with_role(d.node, Role::Decorator).next().is_some();
        !marked && !exported(text, d) && !used(text, d.name, &[d.lines]) && !taken(d.name) && harmless(text, d.node)
            && before.iter().any(|b| b.name == d.name && used(old, b.name, &[b.lines]))
    };
    let first = |text: &Text| all(text).into_iter().find(|d| lost(text, d)).map(|d| d.lines);
    let mut source = new.source.clone();
    let mut next = first(new);
    // What it needed may be of no use either.
    while let Some(at) = next {
        source.replace_range(at.0..at.1, "");
        next = first(&Text::read(&new.path, source.clone())?);
    }
    Some(source)
}
