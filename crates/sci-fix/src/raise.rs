//! Several classes with one parent have the same method: the parent gets it.
use crate::align::{align, Side};
use crate::call::{above, remove, same_meanings, Plan};
use crate::extract::shift;
use crate::project::{free, last, words, Project};
use crate::view::{bound, indent, line_end, line_start, slice, Func, Held};
use crate::Edit;
use sci_engine::pair::Text;
use sci_resolve::unit::ClassDecl;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role};
use std::collections::HashSet;

fn class<'p>(project: &'p Project, f: &Func) -> Option<&'p ClassDecl> {
    project.unit(&f.text.path)?.classes.iter().find(|c| c.node == f.scope)
}

pub fn plan(project: &Project, functions: &[Func]) -> Result<Plan, String> {
    let kept = &functions[0];
    let lang = kept.text.tree.lang;
    // Swift: `override` and `private` would have to be written again on each side.
    let has = matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Php | Lang::Ruby | Lang::CSharp | Lang::Java | Lang::Kotlin);
    if !has || kept.held == Held::Free {
        return Err("they have no class above".into());
    }
    if let Some(holder) = &kept.holder {
        return Err(format!("`{holder}` is what holds it, not the function"));
    }
    let parent = |f: &Func| {
        let class = class(project, f)?;
        let several = class.bases.len() > 1 && matches!(lang, Lang::Python | Lang::Ruby);
        class.bases.first().filter(|_| !several).and_then(last).map(str::to_owned)
    };
    let name = parent(kept).ok_or("they have no class above")?;
    let (unit, base) = project.class(&name).ok_or("they have no class above")?;
    if base.op == Op::Interface || base.op == Op::Trait || unit.lang != lang {
        return Err("they have no class above".into());
    }
    let mut group: Vec<(usize, &Func)> = Vec::new();
    for (i, f) in functions.iter().enumerate() {
        let twice = group.iter().any(|g| g.1.text.path == f.text.path && g.1.scope == f.scope);
        if parent(f).as_ref() == Some(&name) && f.name == kept.name && f.held == kept.held && !twice && same(kept, f) && crate::call::same_wrapped(project, kept, f).is_ok() {
            group.push((i, f));
        }
    }
    if group.len() < 2 {
        return Err("they belong to two classes".into());
    }
    let own: HashSet<&str> = group.iter().map(|g| g.1.owner.as_str()).collect();
    let ancestors = project.above(&name);
    if project.defines(&name, &kept.name) || ancestors.iter().any(|c| project.defines(c, &kept.name)) {
        return Err("the class above has its own".into());
    }
    // Others below may be asked which methods they have, or take one from a library.
    if project.below(&name).iter().any(|c| !own.contains(c.as_str())) {
        return Err("other classes would get it too".into());
    }
    let there = project.text(&unit.path);
    let there = there.as_ref().as_ref().ok_or("it cannot be read")?;
    let text = moved(kept)?;
    members(project, kept, base, &ancestors)?;
    let known = bound(kept.text, &[kept.node]);
    let mut names = free(kept.text, &[kept.anchor], &known);
    names.remove(&kept.name);
    for (_, f) in &group {
        if project.on_page(lang, &f.name) {
            return Err("a page calls it by its name".into());
        }
        if f.text.path == there.path {
            continue;
        }
        if matches!(lang, Lang::Php | Lang::CSharp | Lang::Java | Lang::Kotlin) && namespace(f.text) != namespace(there) {
            return Err("they are in two namespaces".into());
        }
        project.stands(lang, f.slice(f.node), &there.path, &f.text.path)?;
        if let Some(name) = unread(there, f, &names) {
            return Err(format!("the file of the class above does not know `{name}`"));
        }
        same_meanings(project, there, f.text, &names)?;
    }

    let mut edits = vec![insert(there, base.node, &text, indent(&kept.text.source, kept.text.tree.node(kept.anchor).start as usize))?];
    edits.extend(group.iter().map(|g| remove(g.1)));
    let how = format!("{} has {} for {} {}", name, kept.name, group.len(), if group.len() == 1 { "class" } else { "classes" });
    // The one that stays counts as merged: its code moves too.
    Ok(Plan { edits, merged: group.iter().map(|g| g.0).collect(), refused: Vec::new(), how, forced: false })
}

/// C#: a name that the file above never writes, when it does not open all the namespaces of this one.
fn unread(there: &Text, f: &Func, names: &HashSet<String>) -> Option<String> {
    if there.tree.lang != Lang::CSharp {
        return None;
    }
    let opened = |t: &Text| t.source.lines().map(|l| l.trim_start_matches('\u{feff}').trim().to_owned()).filter(|l| l.starts_with("using ") && l.ends_with(';')).collect::<HashSet<_>>();
    if opened(f.text).is_subset(&opened(there)) {
        return None;
    }
    let known: HashSet<&str> = words(&there.source).collect();
    let tree = &f.text.tree;
    let marks = tree.with_role(f.node, Role::Decorator).flat_map(|d| words(tree.name(d)));
    let mut missing: Vec<&str> = names.iter().map(String::as_str).chain(marks).filter(|w| w.starts_with(char::is_uppercase) && !known.contains(w)).collect();
    missing.sort_unstable();
    missing.first().map(|w| (*w).to_owned())
}

fn namespace(text: &Text) -> Option<&str> {
    if matches!(text.tree.lang, Lang::Java | Lang::Kotlin) {
        return Some(crate::import::jvm_package(text));
    }
    text.source.lines().find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("namespace ")).map(|n| n.trim_end_matches(['{', ';', ' ']))
}

/// The same declaration: decorators, types and all.
fn same(a: &Func, b: &Func) -> bool {
    let (x, y) = (bound(a.text, &[a.node]), bound(b.text, &[b.node]));
    let head = |f: &Func| f.text.source[f.text.tree.node(f.anchor).start as usize..f.text.tree.node(f.body).start as usize].split_whitespace().collect::<Vec<_>>().join(" ");
    let (ra, rb) = ([a.node], [b.node]);
    head(a) == head(b)
        && align(Side { text: a.text, roots: &ra, bound: &x, own: "" }, Side { text: b.text, roots: &rb, bound: &y, own: "" }).is_some_and(|al| al.holes.is_empty())
}

/// The lines of the method, as a class above can have them.
fn moved(f: &Func) -> Result<String, String> {
    let (source, tree) = (&f.text.source, &f.text.tree);
    let n = tree.node(f.anchor);
    let start = above(source, line_start(source, n.start as usize));
    let mut text = source[start..line_end(source, n.end as usize)].trim_end().to_owned();
    let code = f.slice(f.anchor);
    let head = code.get(..tree.node(f.body).start.saturating_sub(n.start) as usize).unwrap_or(code);
    if f.has(|k| k == Kind::Super) || code.contains("super") || code.contains("this.#") || code.contains("__class__") {
        return Err("it depends on its class".into());
    }
    if f.is(flag::CONSTRUCTOR) || ["override ", "virtual ", "abstract ", "new ", "@Override"].iter().any(|w| head.contains(w)) {
        return Err("it depends on its class".into());
    }
    match f.text.tree.lang {
        Lang::Php | Lang::CSharp | Lang::TypeScript | Lang::Java | Lang::Kotlin if head.contains("private ") => text = text.replacen("private ", "protected ", 1),
        Lang::CSharp if !["public ", "protected ", "internal "].iter().any(|w| head.contains(w)) => {
            return Err("nothing says who sees it".into());
        }
        _ => {}
    }
    Ok(text)
}

/// What it uses of its object must be there in the class above.
fn members(project: &Project, f: &Func, base: &ClassDecl, ancestors: &HashSet<String>) -> Result<(), String> {
    let tree = &f.text.tree;
    let own = class(project, f).ok_or("its class is not known")?;
    let holds = |c: &ClassDecl, m: &str| project.defines(&c.name, m) || c.fields.iter().any(|(n, _)| **n == *m);
    let up = |m: &str| holds(base, m) || ancestors.iter().filter_map(|c| project.class(c)).any(|(_, c)| holds(c, m));
    // `new Reader(this)`: what takes it may want the class below.
    let typed = matches!(tree.lang, Lang::TypeScript | Lang::Php | Lang::CSharp | Lang::Java | Lang::Kotlin);
    if typed && tree.subtree(f.body).any(|id| tree.node(id).kind == Kind::This && tree.node(id).role != Role::Object) {
        return Err("it gives its object away, as one of its own class".into());
    }
    for id in tree.subtree(f.node) {
        let name = tree.name(id);
        let object = tree.child(id, Role::Object);
        let ours = |o: NodeId| tree.node(o).kind == Kind::This || f.receiver.is_some_and(|r| tree.name(o) == r);
        let member = match tree.node(id).kind {
            Kind::Member => object.is_some_and(ours),
            // Without `this`, in Ruby, C#, Java and Kotlin.
            Kind::Name => matches!(tree.lang, Lang::Ruby | Lang::CSharp | Lang::Java | Lang::Kotlin),
            _ => false,
        };
        if !member || name == f.name || up(name) {
            continue;
        }
        let written = object.map_or("", |o| slice(f.text, o));
        let strict = tree.node(id).kind == Kind::Member && (matches!(tree.lang, Lang::TypeScript | Lang::CSharp | Lang::Java | Lang::Kotlin) || matches!(written, "self" | "static") && tree.lang == Lang::Php);
        if strict || holds(own, name) {
            return Err(format!("the class above has no {name}"));
        }
    }
    Ok(())
}

/// At the end of the class.
fn insert(text: &Text, class: NodeId, code: &str, from: &str) -> Result<Edit, String> {
    let (tree, source) = (&text.tree, &text.source);
    let body = tree.child(class, Role::Body).ok_or("the class above has no body")?;
    let last = tree.children(body).last().ok_or("the class above is empty")?;
    let to = indent(source, tree.node(tree.children(body).next().unwrap_or(last)).start as usize).to_owned();
    let mut at = line_end(source, tree.node(last).end as usize);
    if tree.lang != Lang::Python {
        // Before the line that closes it.
        let end = tree.node(class).end as usize;
        at = line_start(source, end.saturating_sub(1)).max(at.min(end));
        if at > end || !source[at..end].trim_start().starts_with(['}', 'e']) {
            return Err("the class above is on one line".into());
        }
    }
    Ok(Edit { path: text.path.clone(), start: at, end: at, text: format!("\n{}\n", shift(code, from, &to)) })
}
