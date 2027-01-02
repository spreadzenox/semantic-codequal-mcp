//! A function written in several files moves to one they can all take it from.
use crate::call::{above, add_params, aligned, callable, named_edits, named_pairs, renamed};
use crate::holes::{Values, MOST};
use crate::place::{self, Home};
use crate::project::{free, words, Project};
use crate::view::{bound, line_end, line_start, Func, Held};
use crate::{import, Edit};
use sci_uast::{Kind, Lang};

pub struct Gathered {
    pub edits: Vec<Edit>,
    pub how: String,
    pub name: String,
    pub path: String,
    pub left: Vec<String>,
    pub doubt: Option<String>,
    pub open: Option<crate::Open>,
}

pub enum Way {
    Moves(Gathered),
    /// One of the copies is already where it belongs.
    Stays(String),
}

pub fn plan(project: &Project, functions: &[Func]) -> Result<Way, String> {
    let lang = functions[0].text.tree.lang;
    let own = |f: &&Func| f.held == Held::Free && f.scope == 0 && place::shares(f.text.tree.lang) && callable(f).is_ok() && !f.has(|k| k == Kind::This);
    let all: Vec<&Func> = functions.iter().filter(own).collect();
    let mut paths: Vec<&str> = all.iter().map(|f| f.text.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.len() < 2 || paths.len() < all.len() {
        return Err("they are not one in each file".into());
    }
    // The one that says most of itself.
    let said = |f: &Func| f.text.source[above(&f.text.source, line_start(&f.text.source, f.text.tree.node(f.anchor).start as usize))..f.text.tree.node(f.anchor).end as usize].len();
    let mut bases: Vec<usize> = (0..all.len()).collect();
    bases.sort_by_key(|i| (std::cmp::Reverse(said(all[*i])), *i));
    let mut why = String::from("the statements differ");
    for base in bases.into_iter().take(3) {
        let kept = all[base];
        let mut values = Values::new(kept.text);
        let (mut with, mut left) = (vec![kept], Vec::new());
        for f in all.iter().filter(|f| !std::ptr::eq(**f, kept)) {
            match aligned(project, kept, f) {
                Ok((map, holes)) if values.fits(&holes, f.text) && map.iter().enumerate().all(|(i, j)| i == *j) => {
                    values.add(holes, f.text);
                    with.push(f);
                }
                Ok(_) => left.push(format!("{}: more than {MOST} values differ", f.name)),
                Err(no) => left.push(format!("{}: {no}", f.name)),
            }
        }
        if with.len() < 2 {
            why = left.first().map_or(why, |l| l.clone());
            continue;
        }
        match moved(project, kept, &with, &values, lang) {
            Ok(Way::Moves(mut done)) => {
                done.left.extend(left);
                return Ok(Way::Moves(done));
            }
            Ok(stays) => return Ok(stays),
            Err(no) => why = no,
        }
    }
    Err(why)
}

/// A function of the same name, already exported outside these files, that
/// does the same work: the copies call it instead of a second one being
/// written. Exported under that name and not proven the same, nothing is
/// written until a name is given: `Err` says why.
pub fn existing(project: &Project, functions: &[Func]) -> Result<Option<Gathered>, String> {
    if project.chosen.borrow().is_some() || functions.is_empty() {
        return Ok(None);
    }
    let lang = functions[0].text.tree.lang;
    let own = |f: &Func| f.held == Held::Free && f.scope == 0 && place::shares(f.text.tree.lang);
    if !functions.iter().all(own) {
        return Ok(None);
    }
    let all: Vec<&Func> = functions.iter().collect();
    let name = common(&all, lang);
    if name.is_empty() {
        return Ok(None);
    }
    let tests = functions.iter().all(|f| sci_dup::is_test(&f.text.path));
    let mut wait = None;
    for (unit, decl) in project.named(&name) {
        let path: &str = &unit.path;
        if unit.lang.family() != lang.family() || functions.iter().any(|f| f.text.path == path) || sci_dup::is_test(path) && !tests {
            continue;
        }
        let held = project.text(path);
        let Some(text) = &*held else { continue };
        let Ok(cand) = Func::of(text, decl.node) else { continue };
        if cand.scope != 0 || !exported(project, &cand) {
            continue;
        }
        let taken = functions.iter().any(|f| project.links().from(&f.text.path).any(|p| p == path));
        if !taken && !functions.iter().all(|f| place::named(project, text, f.text).is_ok()) {
            continue;
        }
        let proven = callable(&cand).is_ok() && functions.iter().all(|f| aligned(project, &cand, f).is_ok_and(|(_, holes)| holes.is_empty()));
        if proven {
            if let Ok(plan) = crate::call::plan(project, &cand, &all) {
                let how = format!("{name} is already in {}: the {} file{} that had their own call it", cand.text.path, functions.len(), if functions.len() == 1 { "" } else { "s" });
                return Ok(Some(Gathered { edits: plan.edits, how, name: cand.name.clone(), path: cand.text.path.clone(), left: plan.refused, doubt: None, open: None }));
            }
            continue;
        }
        if wait.is_none() {
            let line = text.source[..text.tree.node(cand.anchor).start as usize].bytes().filter(|b| *b == b'\n').count() + 1;
            wait = Some(format!("`{name}` is already exported by {}:{line}, and is not the same", cand.text.path));
        }
    }
    match wait {
        Some(why) => Err(why),
        None => Ok(None),
    }
}

/// Whether the file exports `f` under its name, or it is public where
/// nothing is exported by a word.
fn exported(project: &Project, f: &Func) -> bool {
    match f.text.tree.lang {
        Lang::JavaScript | Lang::TypeScript => f.slice(f.anchor).starts_with("export ") || f.text.source[..f.text.tree.node(f.anchor).start as usize].ends_with("export ") || project.unit(&f.text.path).is_some_and(|u| u.exports.iter().any(|(n, _)| &**n == f.name.as_str())),
        Lang::Python => !f.name.starts_with('_'),
        _ => false,
    }
}

fn moved(project: &Project, kept: &Func, with: &[&Func], values: &Values, lang: Lang) -> Result<Way, String> {
    let used: Vec<String> = bound(kept.text, &[kept.node]).into_iter().chain(free(kept.text, &[kept.node], &Default::default())).collect();
    let holes = values.parameters(project, &used)?;
    if let Some(h) = holes.iter().find(|h| h.vague) {
        return Err(format!("no name says what `{}` is", h.values[0]));
    }
    let used = |f: &Func| project.links().users(&f.text.path, &f.name);
    let mut follow: Vec<(String, String)> = Vec::new();
    if let Some(f) = with.iter().filter(|f| !used(f).is_empty()).max_by_key(|f| (used(f).len(), std::cmp::Reverse(&f.text.path))) {
        let private = lang == Lang::Python && with.iter().all(|f| used(f).is_empty() || f.name.starts_with('_') && !f.name.starts_with("__"));
        if !private {
            // It keeps its place: those that take it would all have to change.
            return Ok(Way::Stays(f.text.path.clone()));
        }
        // Said to be private and taken by others: shared under a name that is not.
        for f in with {
            follow.extend(used(f).into_iter().map(|u| (u.to_owned(), f.name.clone())));
        }
        let known = |p: &str| with.iter().any(|f| f.text.path == p) || follow.iter().any(|(u, _)| u == p);
        if follow.len() > 6 || with.iter().any(|f| project.holding(&f.name).any(|p| !known(p) && project.unit(p).is_some_and(|u| u.functions.iter().all(|g| *g.name != *f.name)))) {
            return Err("its name is known elsewhere".into());
        }
    }
    let followers: Vec<_> = follow.iter().filter(|(u, _)| with.iter().all(|f| f.text.path != *u)).map(|(u, n)| (project.text(u), n)).collect();
    // Given to others by one of them, though nobody takes it yet.
    if lang != Lang::Python {
        let mut told = with.iter().filter(|f| f.slice(f.anchor).starts_with("export ") || f.text.source[..f.text.tree.node(f.anchor).start as usize].ends_with("export "));
        if let (Some(f), None) = (told.next(), told.next()) {
            return Ok(Way::Stays(f.text.path.clone()));
        }
    }
    let mut name = common(with, lang);
    let mut open = None;
    let apart = with.iter().find_map(|f| crate::name::apart(&name, &f.name));
    if crate::name::thin(&name) || apart.is_some() {
        match project.chosen.borrow().as_ref() {
            Some(chosen) => name = chosen.name.clone(),
            None => open = Some(crate::Open { name: name.clone(), names: apart.filter(|n| !crate::name::thin(n)).map(|n| crate::holes::styled(&n, kept.text)).into_iter().collect(), ..Default::default() }),
        }
    }
    let mut texts: Vec<&sci_engine::pair::Text> = with.iter().map(|f| f.text).collect();
    for (t, _) in &followers {
        texts.push((**t).as_ref().ok_or("it cannot be read")?);
    }
    let mut needs = free(kept.text, &[kept.node], &bound(kept.text, &[kept.node]));
    needs.remove(&kept.name);
    let source = &kept.text.source;
    let n = kept.text.tree.node(kept.anchor);
    let (from, to) = (above(source, line_start(source, n.start as usize)), line_end(source, n.end as usize));
    let home = place::choose(project, &texts, kept.text, &needs, &source[from..to], &name)?;
    if texts.iter().any(|t| t.path == home.path) {
        return Ok(Way::Stays(home.path));
    }
    project.stands(lang, kept.slice(kept.node), &kept.text.path, &home.path)?;
    // The function under its new name, with a parameter for each value that differs.
    let facts = kept.facts();
    let mut inside: Vec<Edit> = Vec::new();
    for hole in &holes {
        inside.extend(hole.places.iter().map(|p| Edit::node(kept.text, *p, hole.at(kept.text, *p, facts))));
    }
    if !holes.is_empty() {
        let list = holes.iter().map(|h| h.written(facts)).collect::<Result<Vec<_>, _>>()?;
        inside.push(add_params(kept, &list.join(", "))?);
    }
    let body = kept.text.tree.node(kept.body).start as usize;
    let head = n.start as usize;
    let at = source[head..body].find(&kept.name).map(|i| head + i).ok_or("it has no name")?;
    inside.push(Edit { path: String::new(), start: at, end: at + kept.name.len(), text: name.clone() });
    let tree = &kept.text.tree;
    if tree.subtree(kept.node).any(|id| tree.node(id).kind == Kind::Name && tree.node(id).start as usize >= body && tree.name(id) == kept.name) {
        return Err("it calls itself".into());
    }
    if lang != Lang::Python && !source[head..].starts_with("export ") {
        inside.push(Edit { path: String::new(), start: head, end: head, text: "export ".into() });
    }
    inside.retain(|e| e.start >= from && e.end <= to);
    for e in &mut inside {
        (e.start, e.end) = (e.start - from, e.end - from);
    }
    let code = crate::apply(&source[from..to], inside.iter().collect())?;
    let code = if code.ends_with('\n') { code } else { format!("{code}\n") };
    // What only another copy says of it is said of the one that is left.
    let doc = with.iter().filter(|_| lang != Lang::Python && from == line_start(source, head)).find_map(|f| documented(f));
    let code = single(doc.unwrap_or_default() + &code);
    let from: Vec<(&sci_engine::pair::Text, Vec<(usize, usize)>)> = with.iter().map(|f| {
        let n = f.text.tree.node(f.anchor);
        (f.text, vec![(n.start as usize, n.end as usize)])
    }).collect();
    let (needs, moved) = crate::carry::leave(project, &home, kept.text, &from)?;
    let mut edits = put(project, &home, kept.text, &(needs + &code))?;
    edits.extend(moved);
    for (i, f) in with.iter().enumerate() {
        let extra: Vec<String> = holes.iter().map(|h| h.values[if i == 0 { 0 } else { i }].clone()).collect();
        if f.name != name && words(&f.text.source).any(|w| w == name) {
            return Err(format!("{name} is another thing there"));
        }
        if f.slice(f.anchor).starts_with("export ") {
            return Err("it is used elsewhere".into());
        }
        let map: Vec<usize> = (0..kept.params.len().min(f.params.len())).collect();
        let pairs = named_pairs(kept, f, &map);
        edits.extend(renamed(f, &name, &extra, &pairs)?);
        edits.push(taken(project, &home, kept.text, f.text, &name)?);
    }
    for (t, old) in &followers {
        let t = (**t).as_ref().ok_or("it cannot be read")?;
        if words(&t.source).any(|w| w == name) {
            return Err(format!("{name} is another thing there"));
        }
        edits.extend(follows(t, old, &name));
        let pairs = with.iter().find(|f| &f.name == *old).map_or_else(Vec::new, |f| {
            let map: Vec<usize> = (0..kept.params.len().min(f.params.len())).collect();
            named_pairs(kept, f, &map)
        });
        for id in 0..t.tree.nodes.len() as sci_uast::NodeId {
            if t.tree.node(id).kind == Kind::Call && t.tree.child(id, sci_uast::Role::Callee).is_some_and(|c| t.tree.name(c) == *old) {
                edits.extend(named_edits(t, id, &pairs)?);
            }
        }
        edits.push(taken(project, &home, kept.text, t, &name)?);
    }
    let how = format!("{name} moves to {}, for the {} file{} that had it", home.path, with.len(), if with.len() == 1 { "" } else { "s" });
    Ok(Way::Moves(Gathered { edits, how, name, path: home.path, left: Vec::new(), doubt: None, open }))
}

/// The block of documentation above a function.
fn documented(f: &Func) -> Option<String> {
    let source = &f.text.source;
    let end = line_start(source, f.text.tree.node(f.anchor).start as usize);
    let block = &source[above(source, end)..end];
    block.trim_start().starts_with("/**").then(|| block.to_owned())
}

/// Documentation that starts the code no longer says that it is a copy.
pub fn single(mut code: String) -> String {
    while let Some((from, to)) = code.starts_with("/*").then(|| code.find("*/")).flatten().and_then(|end| code[..end].match_indices('(').find_map(|(i, _)| {
        let to = i + code[i..end].find(')')?;
        ["mirror", "same as", "copy of", "copied", "duplicate"].iter().any(|w| code[i..to].to_lowercase().contains(w)).then_some((i, to + 1))
    })) {
        let start = code[..from].trim_end_matches(' ').len();
        code.replace_range(start..to, "");
    }
    code
}

/// Every use of a name that a file imports, under its new one.
fn follows(text: &sci_engine::pair::Text, old: &str, new: &str) -> Vec<Edit> {
    let tree = &text.tree;
    (0..tree.nodes.len() as sci_uast::NodeId).filter(|id| {
        let mut at = *id;
        while tree.node(at).kind == Kind::Name && at != 0 && tree.node(text.parents[at as usize]).kind == Kind::ImportName { at = text.parents[at as usize]; }
        tree.node(*id).kind == Kind::Name && tree.name(*id) == old && at == *id
    }).map(|id| Edit::node(text, id, new.to_owned())).collect()
}

/// The import of `name` from where it is now.
pub fn taken(project: &Project, home: &Home, from: &sci_engine::pair::Text, user: &sci_engine::pair::Text, name: &str) -> Result<Edit, String> {
    // Files of one module see each other without an import.
    if user.tree.lang == Lang::Swift {
        let there = project.text(&home.path);
        if there.as_ref().as_ref().is_some_and(|t| crate::swift::one_module(project, t, user)) {
            return Ok(Edit { path: user.path.clone(), start: crate::IMPORT, end: crate::IMPORT, text: String::new() });
        }
    }
    let module = if home.fresh.is_some() {
        place::fresh_name(project, &home.path, &home.module, from, user)?
    } else {
        let text = project.text(&home.path);
        place::named(project, text.as_ref().as_ref().ok_or("it cannot be read")?, user)?
    };
    Ok(import::taken(user, &module, name, None))
}

/// The code at the end of its new file, or as a new file with what it imports.
pub fn put(project: &Project, home: &Home, from: &sci_engine::pair::Text, code: &str) -> Result<Vec<Edit>, String> {
    if let Some(head) = &home.fresh {
        let start = sci_engine::pair::Text::read(&home.path, format!("{head}{code}")).ok_or("it cannot be read")?;
        let mut source = crate::heads::take(project, &start, &home.takes).ok_or("it cannot be read")?;
        source = styled(&source, from, &home.takes);
        if from.tree.lang == Lang::Python {
            // Two empty lines before the first function.
            let at = source.find(code).ok_or("it cannot be read")?;
            if at > 0 {
                source = format!("{}\n\n\n{code}", source[..at].trim_end());
            }
        }
        return Ok(vec![Edit { path: home.path.clone(), start: 0, end: 0, text: source }]);
    }
    let text = project.text(&home.path);
    let text = text.as_ref().as_ref().ok_or("it cannot be read")?;
    let (tree, source) = (&text.tree, &text.source);
    // Below the last function, above what runs when the file is started.
    let last = tree.children(0).filter(|c| !matches!(tree.node(*c).kind, Kind::If | Kind::Call)).last();
    let at = last.map_or(source.len(), |c| line_end(source, tree.node(c).end as usize));
    let gap = if from.tree.lang == Lang::Python { "\n\n" } else { "\n" };
    let start = if source[..at].ends_with('\n') || at == 0 { "" } else { "\n" };
    let end = if source[at..].trim().is_empty() { "" } else { "\n" };
    let mut edits = vec![Edit { path: home.path.clone(), start: at, end: at, text: format!("{start}{gap}{code}{end}") }];
    edits.extend(home.takes.iter().map(|t| if t.typed { import::typed(text, &t.module, &t.name, t.alias.as_deref()) } else { import::taken(text, &t.module, &t.name, t.alias.as_deref()) }));
    Ok(edits)
}

/// A new file takes the quotes and the ending most used in the file the
/// code comes from, in the imports written for it.
fn styled(source: &str, from: &sci_engine::pair::Text, takes: &[crate::heads::Take]) -> String {
    if !matches!(from.tree.lang, Lang::JavaScript | Lang::TypeScript) || takes.is_empty() {
        return source.to_owned();
    }
    let double = from.source.matches('"').count();
    let single = from.source.matches('\'').count();
    if double == single {
        return source.to_owned();
    }
    let quote = if double > single { '"' } else { '\'' };
    let other = if quote == '"' { '\'' } else { '"' };
    let end = crate::call::ending(from, ";");
    let lines: Vec<String> = source
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if !(trimmed.starts_with("import ") || trimmed.starts_with("import{") || trimmed.starts_with("import type ")) {
                return line.to_owned();
            }
            let mut line = line.to_owned();
            for take in takes {
                line = line.replace(&format!("{other}{}{other}", take.module), &format!("{quote}{}{quote}", take.module));
            }
            let cut = line.trim_end();
            if end == ";" {
                if cut.ends_with(';') { line } else { format!("{cut};") }
            } else {
                let stripped = cut.strip_suffix(';').map(str::to_owned);
                stripped.unwrap_or(line)
            }
        })
        .collect();
    let mut out = lines.join("\n");
    if source.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// The name for all: theirs when it is one, else the one that says most.
fn common(with: &[&Func], lang: Lang) -> String {
    let bare = |n: &str| if lang == Lang::Python { n.trim_start_matches('_').to_owned() } else { n.to_owned() };
    let mut names: Vec<String> = with.iter().map(|f| bare(&f.name)).collect();
    let count = |n: &String| with.iter().filter(|f| bare(&f.name) == *n).count();
    names.sort_by_key(|n| (std::cmp::Reverse(count(n)), std::cmp::Reverse(crate::extract::parts(n).len()), n.clone()));
    names.remove(0)
}
