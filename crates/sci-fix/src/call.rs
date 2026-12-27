//! One copy is kept, the others call it: their body becomes a call, or they go
//! when all that names them is known.
use crate::align::{align, tokens, Side};
use crate::holes::{Values, MOST};
use crate::import;
use crate::project::{free, words, Meaning, Project};
use crate::view::{bound, line_end, line_start, slice, Func, Held};
use crate::Edit;
use sci_engine::pair::Text;
use std::collections::HashSet;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role};

/// What the kept function becomes, and what each of the others does.
pub struct Plan {
    pub edits: Vec<Edit>,
    /// Which of the others now use it.
    pub merged: Vec<usize>,
    pub refused: Vec<String>,
    pub how: String,
    /// A function gets a parameter to do what another one is named after.
    pub forced: bool,
}

pub fn plan(project: &Project, kept: &Func, others: &[&Func]) -> Result<Plan, String> {
    callable(kept)?;
    let mut values = Values::new(kept.text);
    let mut merged = Vec::new();
    let mut refused = Vec::new();
    let mut maps = Vec::new();
    for (i, other) in others.iter().enumerate() {
        match aligned(project, kept, other) {
            Ok((map, holes)) if values.fits(&holes, other.text) => {
                values.add(holes.clone(), other.text);
                if kept.facts().typed {
                    values.typed(&holes, |x| project.value(kept.text, &[kept.node], x, 6), |y| project.value(other.text, &[other.node], y, 6));
                }
                merged.push(i);
                maps.push(map);
            }
            Ok(_) => refused.push(format!("{}: more than {MOST} values differ", other.name)),
            Err(why) => refused.push(format!("{}: {why}", other.name)),
        }
    }
    if merged.is_empty() {
        return Err(refused.first().cloned().unwrap_or_default());
    }
    let facts = kept.facts();
    let holes = values.parameters(project, &bound(kept.text, &[kept.node]).into_iter().chain(free(kept.text, &[kept.node], &HashSet::new())).collect::<Vec<_>>())?;
    let mut edits = Vec::new();
    if !holes.is_empty() {
        let default = facts.default.ok_or("the language has no default values")?;
        if kept.is(flag::METHOD) && kept.text.tree.name(kept.node).contains('.') {
            return Err("its declaration is elsewhere".into());
        }
        if facts.named.is_none() && holes.iter().any(|h| h.name.starts_with("number") || h.name.starts_with("enabled")) {
            return Err("a number alone says nothing where it is called".into());
        }
        only_called(project, kept)?;
        let mut list = Vec::new();
        for hole in &holes {
            let param = hole.written(facts)?;
            list.push(default.replace("{name}", &param).replace("{value}", &hole.values[0]));
            for place in &hole.places {
                edits.push(Edit::node(kept.text, *place, hole.at(kept.text, *place, facts)));
            }
        }
        edits.push(add_params(kept, &list.join(", "))?);
    }
    let mut done = Vec::new();
    for ((nth, i), map) in merged.iter().enumerate().zip(&maps) {
        let other = others[*i];
        let extra: Vec<String> = holes
            .iter()
            .map(|h| match facts.named {
                Some(named) => named.replace("{name}", &h.name).replace("{value}", &h.values[nth + 1]),
                None => h.values[nth + 1].clone(),
            })
            .collect();
        match replace(project, kept, other, map, &extra) {
            Ok(more) => {
                edits.extend(more);
                done.push(*i);
            }
            Err(why) => refused.push(format!("{}: {why}", other.name)),
        }
    }
    if done.is_empty() {
        return Err(refused.first().cloned().unwrap_or_default());
    }
    let how = if holes.is_empty() {
        format!("{} does the work of {}", kept.name, listed(&done, others))
    } else {
        let names: Vec<&str> = holes.iter().map(|h| h.name.as_str()).collect();
        format!("{} takes {} and does the work of {}", kept.name, names.join(", "), listed(&done, others))
    };
    let forced = !holes.is_empty() && done.iter().any(|i| others[*i].name != kept.name);
    Ok(Plan { edits, merged: done, refused, how, forced })
}

fn listed(done: &[usize], others: &[&Func]) -> String {
    let mut names: Vec<&str> = done.iter().map(|i| others[*i].name.as_str()).collect();
    names.dedup();
    names.join(", ")
}

/// May another function call it, as it is?
fn callable(f: &Func) -> Result<(), String> {
    if f.name.is_empty() {
        return Err("it has no name".into());
    }
    let tree = &f.text.tree;
    for d in tree.with_role(f.node, Role::Decorator) {
        let name = tree.name(d);
        let plain = matches!(name, "staticmethod" | "classmethod" | "inline" | "must_use" | "allow" | "doc" | "nodiscard" | "MethodImpl" | "override" | "typing.override");
        if !plain {
            return Err(format!("`{name}` runs around it"));
        }
    }
    if f.is(flag::CONSTRUCTOR | flag::ACCESSOR | flag::DECLARATION) {
        return Err("a constructor or a property is not called by name".into());
    }
    if f.held == Held::Class && f.name.starts_with("__") {
        return Err("the language calls it".into());
    }
    if tested(f) {
        return Err("a test is not called by another one".into());
    }
    if matches!(f.name.as_str(), "main" | "init") {
        return Err("the program starts there".into());
    }
    Ok(())
}

/// Run by the test runner, which knows it by its name.
pub fn tested(f: &Func) -> bool {
    sci_dup::is_test(&f.text.path)
        && ["test", "Test", "Benchmark", "Example", "Fuzz"].iter().any(|p| f.name.starts_with(p))
}

type Map = Vec<usize>;

/// Which parameter of `other` each parameter of `kept` is, and what differs.
fn aligned(project: &Project, kept: &Func, other: &Func) -> Result<(Map, Vec<(NodeId, NodeId)>), String> {
    if other.name.is_empty() {
        return Err("it has no name".into());
    }
    if kept.held != other.held && !(kept.held == Held::Free && other.held == Held::Static) {
        return Err("one has an object, the other not".into());
    }
    if kept.is(flag::ASYNC) != other.is(flag::ASYNC) || kept.is(flag::GENERATOR) != other.is(flag::GENERATOR) {
        return Err("one is asynchronous, the other not".into());
    }
    if kept.is(flag::GENERATOR) || kept.has(|k| matches!(k, Kind::Yield | Kind::YieldFrom)) {
        return Err("it yields".into());
    }
    same_heads(kept, other)?;
    let (ta, tb) = (&kept.text.tree, &other.text.tree);
    let roots = |f: &Func| f.params.iter().map(|p| p.node).chain([f.body]).collect::<Vec<_>>();
    let (ra, rb) = (roots(kept), roots(other));
    let (ba, bb) = (bound(kept.text, &[kept.node]), bound(other.text, &[other.node]));
    let a = Side { text: kept.text, roots: &ra, bound: &ba, own: &kept.name };
    let b = Side { text: other.text, roots: &rb, bound: &bb, own: &other.name };
    let shaped = align(a, b).filter(|_| kept.params.len() == other.params.len());
    if kept.text.path != other.text.path {
        meanings(project, kept, other)?;
    }
    comments(kept, other)?;
    Ok(match shaped {
        Some(al) => ((0..kept.params.len()).collect(), al.holes),
        None => {
            // Execution comes last, it is what takes time.
            let map = pairing(kept, other)?;
            let verdict = sci_run::compare((ta, kept.node), (tb, other.node), &sci_run::Budget::default());
            match verdict {
                sci_run::Verdict::Same => {}
                sci_run::Verdict::Equal { assuming, .. } if assuming.is_empty() => {}
                sci_run::Verdict::Equal { assuming, .. } => return Err(format!("equal only if {}", assuming[0])),
                _ => return Err("they do not do the same".into()),
            }
            if let Some(w) = types(kept).symmetric_difference(&types(other)).min() {
                return Err(format!("only one says `{w}`"));
            }
            missed(kept, other)?;
            missed(other, kept)?;
            (map, Vec::new())
        }
    })
}

/// What the execution does not look at: `sum::<f32>()`, `long total`.
fn types(f: &Func) -> HashSet<String> {
    const NUMBERS: [&str; 8] = ["int", "long", "short", "byte", "float", "double", "unsigned", "decimal"];
    let tree = &f.text.tree;
    let n = tree.node(f.body);
    if tree.lang == Lang::Python {
        return HashSet::new();
    }
    let seen: HashSet<&str> = tree.subtree(f.node).filter(|id| tree.node(*id).kind != Kind::Type).flat_map(|id| words(tree.name(id))).collect();
    // The words of the languages are in lower case.
    let typed = |w: &String| NUMBERS.contains(&w.as_str())
        || w.starts_with(char::is_alphabetic) && w.contains(|c: char| c.is_uppercase() || c.is_ascii_digit()) && words(w).eq([w.as_str()]) && !seen.contains(w.as_str());
    tokens(f.text, f.body, (n.start as usize, n.end as usize), &HashSet::new()).into_iter().filter(typed).collect()
}

/// Statements and conditions looked at one by one.
const STATEMENTS: usize = 40;
/// Bytes read again for one of them: a few seconds.
const READ: usize = 2_000_000;

/// Two functions of different shapes are only as equal as their execution
/// shows. Knock out a statement or a condition of one: they must become different, or nothing
/// was seen of what it does. (After "Nanolize Code with Agents", 2612.10354:
/// a check counts only if it notices what is taken away.)
fn missed(f: &Func, other: &Func) -> Result<(), String> {
    let tree = &f.text.tree;
    let nth = tree.functions().position(|g| g == f.node);
    let doc = |n: NodeId| tree.node(n).kind == Kind::Literal;
    let nothing = match tree.lang {
        Lang::Python => "pass",
        Lang::Ruby => "nil",
        _ => "",
    };
    let mut without: Vec<Edit> = Vec::new();
    for id in tree.subtree(f.body).skip(1) {
        let n = tree.node(id);
        if tree.node(f.text.parents[id as usize]).kind == Kind::Block && !doc(id) {
            without.push(Edit::node(f.text, id, nothing.into()));
        }
        // One of two conditions.
        if n.kind == Kind::Binary && matches!(n.op, Op::And | Op::Or) {
            without.extend([Role::Left, Role::Right].iter().filter_map(|r| Some(Edit::node(f.text, id, f.slice(tree.child(id, *r)?).to_owned()))));
        }
    }
    // Each is read again with its whole file.
    if without.len() > STATEMENTS || without.len() * f.text.source.len() > READ {
        return Err("too long to be sure they do the same".into());
    }
    for edit in without {
        let source = crate::apply(&f.text.source, vec![&edit])?;
        let Some(without) = sci_langs::read(&f.text.path, &source) else { continue };
        let Some(g) = nth.and_then(|i| without.functions().nth(i)) else { continue };
        if without.name(g) != tree.name(f.node) {
            continue;
        }
        let verdict = sci_run::compare((&without, g), (&other.text.tree, other.node), &sci_run::Budget::default());
        if matches!(verdict, sci_run::Verdict::Equal { .. } | sci_run::Verdict::Same | sci_run::Verdict::Hollow { .. }) {
            let line = f.text.source[edit.start..edit.end].lines().next().unwrap_or("").chars().take(50).collect::<String>();
            return Err(format!("nothing seen of what `{line}` does"));
        }
    }
    Ok(())
}

/// What is written around the parameters: what it returns, `unsafe`, `where`…
/// Nobody but the compiler knows what fits when it is not the same.
fn same_heads(a: &Func, b: &Func) -> Result<(), String> {
    if a.text.tree.lang == Lang::Python {
        return Ok(());
    }
    // Who may call it, which each keeps for itself.
    const OPEN: [&str; 19] = [
        "public", "private", "protected", "internal", "static", "final", "override", "virtual", "sealed", "export", "default", "inline", "extern",
        "readonly", "pub", "crate", "fn", "func", "function",
    ];
    let of = |f: &Func| {
        let tree = &f.text.tree;
        let left: HashSet<NodeId> = f.params.iter().map(|p| p.node).chain(tree.with_role(f.node, Role::Decorator)).collect();
        let span = (tree.node(f.node).start as usize, tree.node(f.body).start as usize);
        let own = f.name.rsplit(['.', ':']).next().unwrap_or("");
        tokens(f.text, f.node, span, &left).into_iter().filter(|w| !OPEN.contains(&w.as_str()) && w != own).collect::<Vec<_>>()
    };
    if of(a) != of(b) {
        return Err("they are not declared the same".into());
    }
    Ok(())
}

fn pairing(kept: &Func, other: &Func) -> Result<Map, String> {
    let find = |p: &crate::view::Param| other.params.iter().position(|q| q.name == p.name && q.rest == p.rest);
    let by_name: Option<Map> = kept.params.iter().map(find).collect();
    let by_place = (kept.params.len() == other.params.len()).then(|| (0..kept.params.len()).collect());
    let map: Map = by_name.or(by_place).ok_or("their parameters do not line up")?;
    // All but its name: `&mut T` is not `&T`.
    let ty = |f: &Func, i: usize| {
        let p = f.params[i].node;
        let n = f.text.tree.node(p);
        tokens(f.text, p, (n.start as usize, n.end as usize), &HashSet::new()).into_iter().filter(|w| *w != f.params[i].name).collect::<Vec<_>>()
    };
    if kept.text.tree.lang != Lang::Python && map.iter().enumerate().any(|(i, j)| ty(kept, i) != ty(other, *j)) {
        return Err("their parameters have other types".into());
    }
    Ok(map)
}

/// Every name from outside must be the same thing in both files.
fn meanings(project: &Project, kept: &Func, other: &Func) -> Result<(), String> {
    let known = bound(kept.text, &[kept.node]);
    let mut names = free(kept.text, &[kept.node], &known);
    names.remove(&kept.name);
    same_meanings(project, kept.text, other.text, &names)
}

pub fn same_meanings(project: &Project, kept: &Text, other: &Text, names: &HashSet<String>) -> Result<(), String> {
    // C# writes the packages it uses, not what it takes from them.
    let used = |t: &Text| -> HashSet<String> {
        t.source.lines().map(|l| l.trim_start_matches('\u{feff}').trim()).filter(|l| l.starts_with("using ") || l.starts_with("namespace ")).map(|l| l.trim_end_matches(['{', ' ']).to_owned()).collect()
    };
    if kept.tree.lang == Lang::CSharp {
        let (a, b) = (used(kept), used(other));
        if a.is_subset(&b) || b.is_subset(&a) {
            return Ok(());
        }
    }
    for name in names {
        let (a, b) = (project.meaning(&kept.path, name), project.meaning(&other.path, name));
        let own = |m: &Meaning, t: &Text| *m == Meaning::Of(t.path.clone(), name.clone());
        if a == Meaning::Unknown || b == Meaning::Unknown {
            return Err(format!("`{name}` may not be the same in both files"));
        }
        if a != b && !(own(&a, kept) && own(&b, other) && twins(kept, other, name)) {
            return Err(format!("`{name}` is not the same in both files"));
        }
    }
    Ok(())
}

/// A constant written the same in both files.
fn twins(kept: &Text, other: &Text, name: &str) -> bool {
    let of = |t: &Text| {
        let tree = &t.tree;
        let id = tree.children(0).find(|c| {
            matches!(tree.node(*c).kind, Kind::Let | Kind::Assign)
                && tree.child(*c, Role::Target).is_some_and(|t| tree.name(t) == name)
        })?;
        let value = tree.child(id, Role::Value)?;
        let fixed = tree.subtree(value).all(|n| matches!(tree.node(n).kind, Kind::Literal | Kind::Name | Kind::Member | Kind::Binary | Kind::Unary | Kind::Tuple));
        fixed.then(|| slice(t, value).to_owned())
    };
    of(kept).is_some_and(|a| of(other) == Some(a))
}

/// What a comment of the copy says must be said by the function kept.
fn comments(kept: &Func, other: &Func) -> Result<(), String> {
    let of = |f: &Func| f.code().map_or("", |(start, end)| &f.text.source[start..end]).to_owned();
    remarks(kept.facts().comment, &of(kept), &of(other))
}

pub fn remarks(mark: &str, kept: &str, other: &str) -> Result<(), String> {
    let of = |code: &str| code.lines().map(|l| l.trim().to_owned()).filter(|l| l.starts_with(mark) || l.starts_with("/*")).collect::<Vec<_>>();
    let known = of(kept);
    match of(other).into_iter().find(|c| !known.contains(c)) {
        Some(c) => Err(format!("the comment `{}` would be lost", c.chars().take(60).collect::<String>())),
        None => Ok(()),
    }
}

/// Nothing holds the function without calling it: one more parameter would be
/// filled by whoever calls it back.
fn only_called(project: &Project, f: &Func) -> Result<(), String> {
    for path in project.holding(&f.name) {
        let text = project.text(path);
        let Some(text) = text.as_ref() else { continue };
        let tree = &text.tree;
        for id in 0..tree.nodes.len() as NodeId {
            let n = tree.node(id);
            let named = matches!(n.kind, Kind::Name | Kind::Member) && tree.name(id) == f.name;
            let above = text.parents[id as usize];
            if named && n.role != Role::Callee && n.role != Role::Target && tree.node(above).kind != Kind::ImportName {
                return Err(format!("{} is also given as a value", f.name));
            }
        }
    }
    if project.overridden(&f.owner, &f.name) || !f.owner.is_empty() && project.above(&f.owner).iter().any(|c| project.defines(c, &f.name)) {
        return Err(format!("another class has its own {}", f.name));
    }
    Ok(())
}

/// The list of parameters, with `more` at the end of the plain ones.
fn add_params(f: &Func, more: &str) -> Result<Edit, String> {
    let tree = &f.text.tree;
    let plain = f.params.iter().rev().find(|p| !p.rest && tree.node(p.node).op != Op::Ref || f.text.tree.lang == Lang::Php && !p.rest);
    let source = &f.text.source;
    if let Some(last) = plain {
        let at = tree.node(last.node).end as usize;
        return Ok(Edit { path: f.text.path.clone(), start: at, end: at, text: format!(", {more}") });
    }
    let head = tree.node(f.node).start as usize;
    let body = tree.node(f.body).start as usize;
    let name = source[head..body].find(&f.name).map_or(head, |i| head + i + f.name.len());
    let open = source[name..body].find('(').map(|i| name + i + 1).ok_or("it has no list of parameters")?;
    let receiver = f.receiver.filter(|_| tree.lang != Lang::Go).is_some();
    let at = if receiver { source[open..].find([',', ')']).map_or(open, |i| open + i) } else { open };
    let text = match (receiver, f.params.is_empty()) {
        (true, _) => format!(", {more}"),
        (false, true) => more.to_owned(),
        (false, false) => format!("{more}, "),
    };
    Ok(Edit { path: f.text.path.clone(), start: at, end: at, text })
}

/// How `other` names `kept`; what has to be written for that.
struct Reach {
    callee: String,
    edits: Vec<Edit>,
    /// The name of `other` is still there once its declaration is gone.
    alias: bool,
}

fn replace(project: &Project, kept: &Func, other: &Func, map: &Map, extra: &[String]) -> Result<Vec<Edit>, String> {
    // It hides the same function of a class above: without it, that one runs.
    let inherits = !other.owner.is_empty() && kept.name == other.name && project.above(&other.owner).contains(&kept.owner);
    if inherits {
        let between = project.above(&other.owner);
        if between.iter().chain([&other.owner]).any(|c| project.twice(c)) {
            return Err("two classes have the name of its own".into());
        }
        let hidden = between.iter().any(|c| *c != kept.owner && project.above(c).contains(&kept.owner) && project.defines(c, &kept.name));
        let doc = |f: &Func| f.text.source[f.text.tree.node(f.body).start as usize..f.code().map_or(0, |c| c.0).max(f.text.tree.node(f.body).start as usize)].trim().to_owned();
        if !doc(other).is_empty() && doc(kept) != doc(other) {
            return Err("its documentation would be lost".into());
        }
        if hidden || !extra.is_empty() || kept.has(|k| k == Kind::Super) || kept.slice(kept.body).contains("super") {
            return Err("the class above does it another way".into());
        }
        return Ok(vec![remove(other)]);
    }
    let reach = reach(project, kept, other)?;
    if kept.name != other.name && kept.code().is_none_or(|(a, b)| kept.text.source[a..b].lines().count() < 3) {
        return Err("too short: its name says more than its code".into());
    }
    if reach.alias && extra.is_empty() {
        let mut edits = reach.edits;
        edits.push(remove(other));
        return Ok(edits);
    }
    if reach.edits.is_empty() {
        if let Ok(edits) = redirect(project, kept, other, map, &reach.callee, extra) {
            return Ok(edits);
        }
    }
    let mut args = arguments(kept, other, map)?;
    args.extend(extra.iter().cloned());
    let mut edits = reach.edits;
    edits.extend(body(other, &format!("{}({})", reach.callee, args.join(", ")))?);
    Ok(edits)
}

/// Replace what a function does by one expression that gives its value.
pub fn body(f: &Func, call: &str) -> Result<Vec<Edit>, String> {
    let lang = f.text.tree.lang;
    let source = &f.text.source;
    let (start, end) = f.code().ok_or("it is empty")?;
    let waits = f.is(flag::ASYNC);
    let value = f.returns();
    let call = match (waits, lang) {
        (false, _) => call.to_owned(),
        (true, Lang::Rust) => format!("{call}.await"),
        (true, _) => format!("await {call}"),
    };
    let block = source[f.text.tree.node(f.body).start as usize..].starts_with('{') || matches!(lang, Lang::Python | Lang::Ruby);
    let text = if !block {
        call
    } else {
        let end = ending(f.text, f.facts().end);
        match lang {
            Lang::Ruby => call,
            Lang::Rust if value => call,
            _ if value => format!("return {call}{end}"),
            _ => format!("{call}{end}"),
        }
    };
    let mut edits = vec![Edit { path: f.text.path.clone(), start, end, text }];
    if lang == Lang::Rust {
        // Nothing changes it any more.
        for p in &f.params {
            if let Some(rest) = f.slice(p.node).strip_prefix("mut ") {
                edits.push(Edit::node(f.text, p.node, rest.to_owned()));
            }
        }
    }
    Ok(edits)
}

/// `;`, unless the file does without.
pub fn ending(text: &Text, usual: &'static str) -> &'static str {
    let script = matches!(text.tree.lang, Lang::TypeScript | Lang::JavaScript);
    if script && !text.source.lines().any(|l| l.ends_with(';')) {
        ""
    } else {
        usual
    }
}

fn arguments(kept: &Func, other: &Func, map: &Map) -> Result<Vec<String>, String> {
    let lang = kept.text.tree.lang;
    let mut out = Vec::new();
    for (p, j) in kept.params.iter().zip(map) {
        let q = &other.params[*j];
        if q.name.is_empty() || q.name == "_" {
            return Err("a parameter has no name".into());
        }
        let written = other.slice(q.node);
        if written.contains("&&") || written.contains("unique_ptr") {
            return Err("a parameter is moved".into());
        }
        let map = other.text.tree.node(q.node).op == Op::MapOf;
        let name = match (lang, q.rest) {
            (Lang::Php, false) => format!("${}", q.name),
            (Lang::Php, true) => format!("...${}", q.name),
            (Lang::Go, true) => format!("{}...", q.name),
            (Lang::TypeScript | Lang::JavaScript, true) => format!("...{}", q.name),
            (Lang::CSharp | Lang::Go, _) => q.name.to_owned(),
            (_, true) if map => format!("**{}", q.name),
            (Lang::Python | Lang::Ruby, true) => format!("*{}", q.name),
            (_, true) => return Err("it takes any number of arguments".into()),
            (Lang::Ruby, _) if written.starts_with('&') => format!("&{}", q.name),
            _ => q.name.to_owned(),
        };
        let modifier = ["ref ", "out ", "in "].into_iter().find(|m| lang == Lang::CSharp && written.starts_with(m));
        out.push(match (p.keyword, lang) {
            (true, Lang::Ruby) => format!("{}: {name}", p.name),
            (true, _) => format!("{}={name}", p.name),
            _ => format!("{}{name}", modifier.unwrap_or("")),
        });
    }
    Ok(out)
}

fn reach(project: &Project, kept: &Func, other: &Func) -> Result<Reach, String> {
    let facts = kept.facts();
    let lang = kept.text.tree.lang;
    let here = |callee: String| Ok(Reach { callee, edits: Vec::new(), alias: false });
    let same = kept.text.path == other.text.path;
    if kept.held == Held::Free {
        if kept.has(|k| k == Kind::This) {
            return Err("it needs an object it is not given".into());
        }
        if !same {
            return match import::name(project, kept, other)? {
                import::Named::Here => here(kept.name.clone()),
                import::Named::Alias(edits) => Ok(Reach { callee: other.name.clone(), edits, alias: true }),
            };
        }
        let tree = &kept.text.tree;
        let around = kept.scope <= other.node && other.node < kept.scope + tree.node(kept.scope).size;
        if !around || lang == Lang::Rust && kept.scope != other.scope {
            return Err("it is not visible from there".into());
        }
        if bound(other.text, &[other.node]).contains(&kept.name) && kept.name != other.name {
            return Err(format!("{} is another thing there", kept.name));
        }
        if !facts.hoisted && kept.node > other.node && matches!(lang, Lang::C | Lang::Cpp) {
            return Err("it is declared below".into());
        }
        return here(kept.name.clone());
    }
    let one_class = if lang == Lang::Go {
        kept.owner == other.owner && import::same_package(kept, other)
    } else {
        same && kept.owner == other.owner && kept.scope == other.scope
    };
    if !one_class {
        if kept.held == Held::Static && lang == Lang::CSharp && import::csharp(project, kept, other) {
            return here(format!("{}.{}", kept.owner, kept.name));
        }
        return Err("they belong to two classes".into());
    }
    if project.overridden(&kept.owner, &kept.name) {
        return Err(format!("a class below has its own {}", kept.name));
    }
    let member = &kept.name;
    here(match (kept.held, lang) {
        (Held::Object | Held::Class, Lang::Python | Lang::Go | Lang::Rust) => {
            format!("{}.{member}", other.receiver.filter(|r| !r.is_empty() && *r != "_").ok_or("its object has no name")?)
        }
        (Held::Object, _) => format!("{}{member}", facts.this),
        (_, Lang::Python | Lang::JavaScript | Lang::TypeScript) => format!("{}.{member}", kept.owner),
        _ => format!("{}{member}", facts.class),
    })
}

/// The lines of a function, with what is attached above them.
pub fn remove(f: &Func) -> Edit {
    let source = &f.text.source;
    let n = f.text.tree.node(f.anchor);
    let start = above(source, line_start(source, n.start as usize));
    let mut end = line_end(source, n.end as usize);
    // One of the two gaps goes with it.
    let before = &source[..start];
    if before.is_empty() || before.ends_with("\n\n") || before.trim_end().ends_with(['{', ':']) {
        while end < source.len() && source[end..line_end(source, end)].trim().is_empty() {
            end = line_end(source, end);
        }
    }
    Edit { path: f.text.path.clone(), start, end, text: String::new() }
}

/// Up over the comments and attributes that touch the line at `at`.
pub fn above(source: &str, mut at: usize) -> usize {
    while at > 0 {
        let up = line_start(source, at - 1);
        let line = source[up..at].trim();
        let attached = ["//", "/*", "*", "#[", "# ", "@", "["].iter().any(|m| line.starts_with(m)) || line == "#";
        if !attached || line.starts_with("#!") {
            break;
        }
        at = up;
    }
    at
}

/// Every use of a private function now names the one kept.
fn redirect(project: &Project, kept: &Func, other: &Func, map: &Map, callee: &str, extra: &[String]) -> Result<Vec<Edit>, String> {
    let (text, tree) = (other.text, &other.text.tree);
    let source = &text.source;
    let script = matches!(tree.lang, Lang::TypeScript | Lang::JavaScript);
    let nested = tree.node(other.scope).kind == Kind::Function;
    let head = source[tree.node(other.anchor).start as usize..].trim_start();
    let hidden = nested || other.is(flag::PRIVATE) || script && other.held == Held::Free && !head.starts_with("export");
    let straight = map.iter().enumerate().all(|(i, j)| i == *j) && kept.params.len() == other.params.len();
    if !hidden || !straight || tree.lang == Lang::Go && other.held == Held::Free && project.holding(&other.name).count() > 1 {
        return Err("it is used elsewhere".into());
    }
    if project.holding(&other.name).any(|p| p != text.path) && !nested {
        return Err("it is used elsewhere".into());
    }
    let gone = remove(other);
    let inside = gone.start..gone.end;
    let mut expected = words(&source[..gone.start]).chain(words(&source[gone.end..])).filter(|w| *w == other.name).count();
    let mut edits = vec![gone];
    let last = callee.rsplit(['.', '>', ':']).next().unwrap_or(callee);
    for id in 0..tree.nodes.len() as NodeId {
        let n = tree.node(id);
        if !matches!(n.kind, Kind::Name | Kind::Member) || tree.name(id) != other.name || inside.contains(&(n.start as usize)) {
            continue;
        }
        if (n.kind == Kind::Member) != (other.held != Held::Free) && !callee.eq(last) {
            return Err("another thing has its name".into());
        }
        let written = &source[n.start as usize..n.end as usize];
        if !written.ends_with(&other.name) || n.role == Role::Target {
            return Err("another thing has its name".into());
        }
        let above = text.parents[id as usize];
        let statement = &source[line_start(source, n.start as usize)..n.start as usize];
        if statement.contains("export") || matches!(tree.node(above).kind, Kind::ImportName | Kind::Entry) {
            return Err("it is used elsewhere".into());
        }
        let end = n.end as usize;
        edits.push(Edit { path: text.path.clone(), start: end - other.name.len(), end, text: last.to_owned() });
        if !extra.is_empty() {
            let call = tree.node(above);
            if n.role != Role::Callee || !source[..call.end as usize].ends_with(')') {
                return Err("it is given as a value".into());
            }
            let at = call.end as usize - 1;
            let more = extra.join(", ");
            let empty = tree.child(above, Role::Arg).is_none();
            let text_ = if empty { more } else { format!(", {more}") };
            // A trailing comma or an argument on its own line.
            if source[..at].trim_end().ends_with(',') || source[..at].ends_with(char::is_whitespace) {
                return Err("its calls are written on several lines".into());
            }
            if tree.with_role(above, Role::Arg).count() != other.params.len() {
                return Err("some calls leave parameters out".into());
            }
            edits.push(Edit { path: text.path.clone(), start: at, end: at, text: text_ });
        }
        expected = expected.checked_sub(1).ok_or("another thing has its name")?;
    }
    if expected > 0 {
        return Err("a comment or a text names it".into());
    }
    Ok(edits)
}
