//! Trips out of the process made one by one, where one would do: commits,
//! relations loaded per element, queries behind a function, requests in line.
use crate::edit::Edits;
use crate::facts::{Called, Cx, How, Repeat};
use crate::find::{Cand, What};
use crate::io::{self, chain, Query, Via};
use crate::size::{self, short, words, Level, Size};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};

fn cand(what: What, at: NodeId, turn: &Repeat, sizes: Vec<Size>, edits: Edits, now: String, then: String) -> Cand {
    Cand { what, at, turn: turn.clone(), sizes, edits, now, then, provided: None, through: None, sized: None, minor: None }
}

const LOTS: &[&str] = &["batch", "batches", "batched", "chunk", "chunks", "chunked", "slice", "slices"];

/// The loop takes many elements at a time already.
pub fn by_lots(cx: &Cx, r: &Repeat) -> bool {
    let by = cx.called(r.node).map_or("", |c| c.name);
    let head = r.over.map(|o| cx.text(o).to_owned()).unwrap_or_default() + " " + &r.bound.join(" ") + " " + by;
    // A cut slice is sized where it is read: short is silent, and a
    // wide cut is told with its bound, not taken for batches.
    let bounded = r.over.is_some_and(|o| size::slice_to(cx, o).is_some());
    words(&head).iter().any(|w| LOTS.contains(&w.as_str()) && !(bounded && matches!(w.as_str(), "slice" | "slices")))
}

/// The turns are steps of a longer work, not elements of a list.
fn steps(cx: &Cx, r: &Repeat) -> bool {
    let head = r.over.map(|o| cx.text(o).to_owned()).unwrap_or_default() + " " + &r.bound.join(" ");
    let long = ["page", "pages", "group", "groups", "retry", "retries", "attempt", "attempts", "queue", "stream", "consumer", "poll"];
    by_lots(cx, r) || words(&head).iter().any(|w| long.contains(&w.as_str()))
}

/// The loop leaves by itself, waits on purpose, or gives its elements away.
fn leaves(cx: &Cx, r: &Repeat) -> bool {
    r.body.iter().flat_map(|b| b.clone()).any(|n| match cx.kind(n) {
        Kind::Return | Kind::Break | Kind::Yield | Kind::YieldFrom => true,
        Kind::Call => cx.called(n).is_some_and(|c| words(c.name).iter().any(|w| matches!(w.as_str(), "sleep" | "delay" | "wait" | "timeout" | "throttle" | "backoff" | "rollback"))),
        _ => false,
    })
}

/// `db.commit()` at the end of each turn.
pub fn commit(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let c = cx.called(id)?;
    let r = c.recv?;
    let named = match (t.lang, c.name) {
        (Lang::Swift, "save") => cx.text(r).ends_with("Context") || cx.text(r) == "context",
        (Lang::CSharp, "SaveChanges" | "SaveChangesAsync") => true,
        (Lang::Java | Lang::Kotlin, "flush" | "commit") if c.args.is_empty() => {
            let on = words(t.name(r));
            on.last().is_some_and(|w| matches!(w.as_str(), "connection" | "conn" | "con" | "session" | "em" | "manager" | "repository" | "repo" | "tx" | "transaction") && (w != "manager" || on[0] == "entity"))
        }
        (Lang::Python, "commit") => {
            let c = chain(cx, r);
            c.last().is_some_and(|l| words(l).iter().any(|w| matches!(w.as_str(), "session" | "db" | "conn" | "connection" | "con" | "database" | "cnx")))
        }
        _ => false,
    };
    let turn = repeats.first()?;
    if !named || turn.over.is_none() || cx.kind(turn.node) != Kind::Loop || steps(cx, turn) || leaves(cx, turn) || cx.failure(id, turn) {
        return None;
    }
    // Straight in the body: neither under a condition nor under a `try`.
    let at = cx.statement(id)?;
    let body = cx.up[at as usize];
    if cx.up[body as usize] != turn.node {
        return None;
    }
    let end = if matches!(t.lang, Lang::CSharp | Lang::Java) && !cx.text(at).ends_with(';') { ";" } else { "" };
    let text = cx.text(at).to_owned() + end;
    let mut edits = Edits::default();
    edits.drop_last(cx, at);
    edits.after(cx, turn.node, &text)?;
    let short_text = short(cx.text(id));
    Some(cand(
        What::Commit,
        id,
        turn,
        vec![size::turns(cx, turn)],
        edits,
        format!("`{short_text}` waits for the disk of the database {}", cx.per_element(id, turn)),
        "one commit after the loop saves them all, or none".into(),
    ))
}

/// Relations the models of this file declare: `(model, name)`, and whether
/// it leads to many.
pub fn relations(tree: &Tree, source: &str) -> Vec<((String, String), bool)> {
    let mut out = Vec::new();
    if !matches!(tree.lang, Lang::Python | Lang::Ruby | Lang::Php) {
        return out;
    }
    let text = |n: NodeId| &source[tree.node(n).start as usize..tree.node(n).end as usize];
    let callee = |n: NodeId| tree.child(n, Role::Callee).map_or("", |c| tree.name(c));
    for class in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Class) {
        let Some(body) = tree.child(class, Role::Body) else { continue };
        let model = tree.name(class).to_owned();
        let mut add = |name: &str, many| out.push(((model.clone(), name.trim_matches([':', '"', '\'']).to_owned()), many));
        for s in tree.children(body) {
            match (tree.lang, tree.node(s).kind) {
                (Lang::Python, Kind::Let | Kind::Assign) => {
                    let (Some(target), Some(v)) = (tree.child(s, Role::Target), tree.child(s, Role::Value)) else { continue };
                    if tree.node(v).kind != Kind::Call {
                        continue;
                    }
                    match callee(v) {
                        "ForeignKey" | "OneToOneField" if text(v).contains("models.") => add(tree.name(target), false),
                        "ManyToManyField" => add(tree.name(target), true),
                        "relationship" if !text(v).contains("lazy") => add(tree.name(target), text(v).contains("back_populates") && tree.name(target).ends_with('s')),
                        _ => {}
                    }
                }
                (Lang::Ruby, Kind::Call) => {
                    let Some(name) = tree.child(s, Role::Arg).filter(|a| tree.node(*a).kind == Kind::Literal) else { continue };
                    match callee(s) {
                        "belongs_to" | "has_one" => add(text(name), false),
                        "has_many" | "has_and_belongs_to_many" => add(text(name), true),
                        _ => {}
                    }
                }
                (Lang::Php, Kind::Function) => {
                    let last = tree.subtree(s).find(|n| tree.node(*n).kind == Kind::Return).and_then(|r| tree.child(r, Role::Value));
                    let made = last.into_iter().flat_map(|v| tree.subtree(v)).filter(|n| tree.node(*n).kind == Kind::Call).map(callee);
                    for name in made {
                        match name {
                            "belongsTo" | "hasOne" | "morphTo" | "morphOne" => add(tree.name(s), false),
                            "hasMany" | "belongsToMany" | "morphMany" | "hasManyThrough" => add(tree.name(s), true),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// `order_items` holds rows of `OrderItem`.
fn class_of(relation: &str) -> String {
    let one = match relation {
        r if r.ends_with("ies") => format!("{}y", &r[..r.len() - 3]),
        r if ["sses", "xes", "ches", "shes"].iter().any(|e| r.ends_with(e)) => r[..r.len() - 2].to_owned(),
        r => r.strip_suffix('s').unwrap_or(r).to_owned(),
    };
    one.split('_').map(|w| w.chars().next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + &w[c.len_utf8()..])).collect()
}

/// `(name, (model, field))`: what `order.positions` gives rows of, and the
/// field of those rows that leads back to the order.
pub fn related(tree: &Tree, source: &str) -> Vec<(String, (String, String))> {
    let mut out = Vec::new();
    let text = |n: NodeId| source.get(tree.node(n).start as usize..tree.node(n).end as usize).unwrap_or("");
    let bare = |s: &str| s.trim_matches([':', '"', '\'', ' ']).to_owned();
    for call in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Call) {
        let name = tree.child(call, Role::Callee).map_or("", |c| tree.name(c));
        let args: Vec<NodeId> = tree.with_role(call, Role::Arg).collect();
        let named = |k: &str| args.iter().copied().find(|a| matches!(tree.node(*a).kind, Kind::NamedArg | Kind::Entry) && text(*a).trim_start().starts_with(k)).and_then(|a| tree.child(a, Role::Value));
        match (tree.lang, name) {
            (Lang::Ruby, "has_many" | "has_and_belongs_to_many") => {
                let Some(first) = args.first() else { continue };
                let relation = bare(text(*first));
                if named("through").is_some() || named("as").is_some() {
                    // The same name leads elsewhere.
                    out.push((relation, Default::default()));
                    continue;
                }
                let model = named("class_name").map_or_else(|| class_of(&relation), |v| bare(text(v)));
                let class = (0..call).rev().find(|c| tree.node(*c).kind == Kind::Class && tree.subtree(*c).contains(&call));
                let field = named("foreign_key").map_or_else(|| class.map_or(String::new(), |c| words(tree.name(c).rsplit(':').next().unwrap_or("")).join("_") + "_id"), |v| bare(text(v)));
                out.push((relation, (model, field)));
            }
            (Lang::Php, "hasMany" | "belongsToMany" | "morphMany") => {
                let Some(model) = args.first().and_then(|a| text(*a).strip_suffix("::class")) else { continue };
                let f = tree.functions().filter(|f| tree.subtree(*f).contains(&call)).last();
                out.extend(f.map(|f| (tree.name(f).rsplit('.').next().unwrap_or("").to_owned(), (model.rsplit('\\').next().unwrap_or(model).to_owned(), String::new()))));
            }
            _ => {}
        }
    }
    if tree.lang == Lang::Python {
        for class in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Class) {
            let Some(body) = tree.child(class, Role::Body) else { continue };
            let model = tree.name(class);
            for (field, v) in tree.children(body).filter(|s| matches!(tree.node(*s).kind, Kind::Let | Kind::Assign)).filter_map(|s| Some((tree.child(s, Role::Target)?, tree.child(s, Role::Value)?))) {
                let key = tree.node(v).kind == Kind::Call && tree.child(v, Role::Callee).is_some_and(|c| tree.name(c) == "ForeignKey");
                if !key || !text(v).contains("models.") {
                    continue;
                }
                let given = tree.with_role(v, Role::Arg).find(|a| tree.node(*a).kind == Kind::NamedArg && tree.name(*a) == "related_name").and_then(|a| tree.child(a, Role::Value));
                out.push((given.map_or_else(|| format!("{}_set", model.to_lowercase()), |g| bare(text(g))), (model.to_owned(), tree.name(field).to_owned())));
            }
        }
    }
    out
}

/// Names given to the calls that load relations with the rows, or to values
/// put on the rows beforehand.
pub fn loaded(tree: &Tree, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    // `prefetch_related = ("tags",)`, `protected $with = ['author']`.
    for n in (0..tree.nodes.len() as NodeId).filter(|n| matches!(tree.node(*n).kind, Kind::Assign | Kind::Let)) {
        let name = tree.child(n, Role::Target).map_or("", |x| tree.name(x)).to_lowercase();
        if ["prefetch", "related", "eager"].iter().any(|w| name.contains(w)) || name.trim_start_matches('$') == "with" {
            let v = tree.child(n, Role::Value).map_or(0..0, |v| tree.subtree(v));
            out.extend(v.filter(|x| tree.node(*x).kind == Kind::Literal).flat_map(|x| tree.name(x).split(|c: char| !c.is_alphanumeric() && c != '_').flat_map(|w| w.split("__")).map(str::to_owned).collect::<Vec<_>>()).filter(|w| !w.is_empty()));
        }
    }
    for n in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Assign) {
        let targets = tree.with_role(n, Role::Target).filter(|x| tree.node(*x).kind == Kind::Member);
        out.extend(targets.filter(|x| tree.child(*x, Role::Object).is_some_and(|o| tree.node(o).kind == Kind::Name && tree.name(o) != "self")).map(|x| tree.name(x).to_owned()));
    }
    for call in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Call) {
        let name = tree.child(call, Role::Callee).map_or("", |c| tree.name(c));
        if matches!(name, "annotate" | "extra") {
            out.extend(tree.with_role(call, Role::Arg).filter(|a| tree.node(*a).kind == Kind::NamedArg).map(|a| tree.name(a).to_owned()));
        }
        if !matches!(name, "select_related" | "prefetch_related" | "Prefetch" | "includes" | "preload" | "eager_load" | "with" | "load" | "loadMissing") {
            continue;
        }
        for a in tree.with_role(call, Role::Arg) {
            let n = tree.node(a);
            let text = source.get(n.start as usize..n.end as usize).unwrap_or("");
            out.extend(text.split(|c: char| !c.is_alphanumeric() && c != '_').flat_map(|w| w.split("__")).filter(|w| !w.is_empty()).map(str::to_owned));
        }
    }
    out
}

/// `queryset.prefetch_related(*names_for(serializer))`.
pub fn computed(tree: &Tree) -> bool {
    (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Call).any(|call| {
        let name = tree.child(call, Role::Callee).map_or("", |c| tree.name(c));
        matches!(name, "select_related" | "prefetch_related" | "loadMissing" | "load") && tree.with_role(call, Role::Arg).any(|a| tree.node(a).kind == Kind::Spread)
    })
}

/// `order.positions.all()`: rows reached from another one, and their model.
fn reached(cx: &Cx, over: NodeId) -> Option<(NodeId, String, Via)> {
    let known = cx.project?;
    let names = chain(cx, over);
    let plain = |n: &str| match cx.t.lang {
        Lang::Python => matches!(n, "all" | "filter" | "exclude" | "order_by" | "distinct" | "annotate"),
        Lang::Ruby => matches!(n, "all" | "where" | "order" | "not" | "distinct" | "find_each"),
        _ => false,
    };
    let at = names.iter().rposition(|n| !plain(n)).filter(|at| *at > 0)?;
    let models = known.related.get(&names[at])?;
    let called = at + 1 < names.len();
    let via = match cx.t.lang {
        Lang::Python if called => Via::Django,
        Lang::Ruby => Via::Rails,
        Lang::Php if !called && cx.kind(over) == Kind::Member => Via::Eloquent,
        _ => return None,
    };
    let model = &models.iter().find(|m| !m.0.is_empty())?.0;
    models.iter().all(|m| m.0.is_empty() || m.0 == *model).then(|| (over, model.clone(), via))
}

/// `Order` in `Order.objects.paid().recent()`.
fn root(cx: &Cx, over: NodeId, depth: u32) -> Option<String> {
    let over = cx.bare(over);
    match cx.kind(over) {
        Kind::Name if depth < 4 => {
            let defs = cx.defs(over);
            root(cx, defs.iter().find(|d| d.how == How::Set)?.value?, depth + 1)
        }
        Kind::Call => {
            let names = chain(cx, over);
            let first = names.first()?.rsplit(['\\', ':']).next()?;
            (names.len() > 1 && first.starts_with(|c: char| c.is_uppercase())).then(|| first.to_owned())
        }
        _ => None,
    }
}

/// The query a loop walks: the node of the chain, and its model.
fn walked(cx: &Cx, over: NodeId, depth: u32) -> Option<(NodeId, String, Via)> {
    let t = cx.t;
    let over = cx.bare(over);
    if depth > 3 {
        return None;
    }
    match cx.kind(over) {
        Kind::Name => {
            let defs = cx.defs(over);
            let [d] = defs[..] else { return None };
            walked(cx, d.value.filter(|_| d.how == How::Set)?, depth + 1)
        }
        // `query[:10]`
        Kind::Index => walked(cx, t.child(over, Role::Object)?, depth + 1),
        Kind::Member => reached(cx, over),
        Kind::Call => {
            let c = cx.called(over)?;
            if matches!(c.name, "enumerate" | "list" | "tqdm") {
                return walked(cx, *c.args.first()?, depth + 1);
            }
            // `.limit(3)`
            if t.subtree(over).any(|n| cx.called(n).is_some_and(|c| matches!(c.name, "limit" | "take" | "first") && c.args.first().is_some_and(|a| cx.text(*a).parse::<u32>().is_ok_and(|n| n < 20)))) {
                return None;
            }
            let names = chain(cx, over);
            if let Some(r) = reached(cx, over) {
                return Some(r);
            }
            let model = names.first()?.rsplit('\\').next()?.to_owned();
            let is_model = model.starts_with(|c: char| c.is_uppercase());
            match t.lang {
                Lang::Python if is_model && names.get(1).is_some_and(|n| n == "objects") => {
                    let rows = names[2..].iter().all(|n| matches!(n.as_str(), "all" | "filter" | "exclude" | "order_by" | "distinct" | "annotate" | "only" | "defer"));
                    rows.then_some((over, model, Via::Django))
                }
                Lang::Ruby if is_model => {
                    let rows = names[1..].iter().all(|n| matches!(n.as_str(), "all" | "where" | "order" | "limit" | "not" | "joins" | "distinct" | "find_each" | "published" | "active" | "recent"));
                    (rows && names.len() > 1).then_some((over, model, Via::Rails))
                }
                Lang::Php if is_model => {
                    let rows = names[1..].iter().all(|n| matches!(n.as_str(), "all" | "where" | "query" | "orderBy" | "latest" | "limit" | "take" | "get" | "whereIn" | "whereNotNull" | "whereNull" | "whereHas"));
                    (rows && names.last().is_some_and(|n| n == "get")).then_some((over, model, Via::Eloquent))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Does what follows `post.comments` read the rows that were loaded? Another
/// condition, or a change, asks the database all the same.
fn loaded_answers(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    let next = cx.up[id as usize];
    if t.node(id).role == Role::Iter {
        return t.lang != Lang::Python;
    }
    let call = cx.up[next as usize];
    match t.lang {
        Lang::Python => {
            let after = cx.up[call as usize];
            t.name(next) == "all" && !(cx.kind(after) == Kind::Member && !matches!(t.name(after), "count" | "exists" | "all"))
        }
        Lang::Ruby => matches!(
            t.name(next),
            "each" | "map" | "size" | "any?" | "empty?" | "to_a" | "length" | "reject" | "flat_map" | "first" | "last" | "present?" | "blank?" | "each_with_index" | "sort_by" | "group_by" | "detect" | "min_by" | "max_by" | "all?" | "none?" | "filter_map"
        ),
        // A property gives the rows, a call gives a query.
        _ => true,
    }
}

/// `post.author.name` for each post of a query that did not load the authors.
pub fn relation(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    // `post.author`, read further, or walked.
    let object = t.child(id, Role::Object)?;
    if cx.kind(id) != Kind::Member || cx.kind(object) != Kind::Name || !matches!(t.node(id).role, Role::Object | Role::Iter) {
        return None;
    }
    let x = t.name(object);
    let turn = repeats.iter().find(|r| r.bound.iter().any(|b| b == x))?;
    if cx.failure(id, turn) {
        return None;
    }
    let (query, model, via) = walked(cx, turn.over?, 0)?;
    let name = t.name(id).to_owned();
    let key = (model.clone(), name.clone());
    let many = *cx.relations.get(&key).or_else(|| cx.project?.relations.get(&key))?;
    // The rows may come loaded with the one they hang on.
    let hangs = !chain(cx, query).first()?.starts_with(|c: char| c.is_uppercase());
    if hangs && cx.project.is_some_and(|p| p.loaded.contains(&name)) {
        return None;
    }
    if many && !loaded_answers(cx, id) {
        return None;
    }
    // The first use tells; the others are the same trip.
    let first = turn.body.iter().flat_map(|b| b.clone()).find(|n| cx.kind(*n) == Kind::Member && t.name(*n) == name && t.child(*n, Role::Object).is_some_and(|o| t.name(o) == x));
    if first != Some(id) {
        return None;
    }
    let mut edits = Edits::default();
    let end = t.node(query).end as usize;
    let how = match via {
        Via::Django if many => format!(".prefetch_related(\"{name}\")"),
        Via::Django => format!(".select_related(\"{name}\")"),
        Via::Rails => format!(".includes(:{name})"),
        _ => format!("->with('{name}')"),
    };
    match cx.called(query) {
        // Before `->get()`.
        Some(c) if via == Via::Eloquent => {
            let at = t.node(c.recv?).end as usize;
            edits.span(at, at, how.clone());
        }
        None if via == Via::Eloquent => edits.span(end, end, format!("(){how}->get()")),
        _ => edits.span(end, end, how.clone()),
    }
    // A few rows each time are many when it is done for many.
    let outer = repeats.iter().skip(1).filter_map(|r| r.over).map(|o| size::size(cx, o)).any(|s| s.level >= Level::Many);
    let named = size::by_name(chain(cx, query).iter().rev().find(|n| cx.project.is_some_and(|p| p.related.contains_key(*n))).map_or("", String::as_str));
    let read = size::size(cx, query);
    let level = match () {
        _ if !hangs => read.level.max(Level::Many),
        _ if outer => Level::Many,
        _ => named.level.min(Level::Many),
    };
    let mut out = cand(
        What::Relation,
        id,
        turn,
        vec![Size { level, why: format!("`{}` is a query", short(cx.text(query))), part: read.part }],
        edits,
        format!("`{x}.{name}` asks the database for each row of `{}`", short(cx.text(query))),
        format!("`{how}` loads them all with the rows"),
    );
    out.minor = hangs.then_some("the rows may come loaded with the one they hang on");
    Some(out)
}

/// `order.positions.filter(…).count()`: the order, and one query for all orders.
///
/// `None` for the object the method belongs to, which Ruby does not write.
pub fn hanging(cx: &Cx, id: NodeId) -> Option<(Option<NodeId>, String)> {
    let t = cx.t;
    let known = cx.project?;
    // Ruby writes no parentheses.
    let called = |n: NodeId| {
        let read = || Some(Called { name: t.name(n), recv: Some(t.child(n, Role::Object)?), args: vec![] });
        cx.called(n).or_else(|| if t.lang == Lang::Ruby && cx.kind(n) == Kind::Member && t.node(n).role != Role::Callee { read() } else { None })
    };
    let c = called(id)?;
    let (ends, goes): (&[&str], &[&str]) = match t.lang {
        Lang::Python => (&["count", "exists", "first", "last", "latest", "get", "aggregate"], &["filter", "exclude", "order_by", "all", "values_list", "values", "distinct", "select_related"]),
        Lang::Ruby => (&["count", "exists?", "pluck", "sum", "maximum", "minimum", "average", "find_by"], &["where", "order", "not", "limit", "distinct", "joins"]),
        Lang::Php => (&["count", "exists", "get", "first", "sum", "max", "min", "avg", "pluck"], &["where", "orderBy", "latest", "whereNull", "whereNotNull", "whereIn", "limit"]),
        _ => return None,
    };
    if !ends.contains(&c.name) || c.args.iter().any(|a| cx.kind(*a) == Kind::Function) {
        return None;
    }
    let mut at = cx.bare(c.recv?);
    let mut more = false;
    let (x, name) = loop {
        match called(at) {
            Some(i) if goes.contains(&i.name) => {
                more |= !i.args.is_empty();
                at = cx.bare(i.recv?);
            }
            Some(i) if t.lang == Lang::Php && i.args.is_empty() => break (Some(i.recv?), i.name),
            Some(i) if t.lang == Lang::Ruby && i.args.is_empty() => break (i.recv, i.name),
            None if t.lang != Lang::Php && cx.kind(at) == Kind::Member => break (Some(t.child(at, Role::Object)?), t.name(at)),
            None if t.lang == Lang::Ruby && cx.kind(at) == Kind::Name && cx.defs(at).is_empty() => break (None, t.name(at)),
            _ => return None,
        }
    };
    let rows = known.related.get(name)?;
    let ((model, field), true) = (rows.first()?, rows.len() == 1) else { return None };
    if model.is_empty() || x.is_some_and(|x| !matches!(cx.kind(x), Kind::Name | Kind::This)) {
        return None;
    }
    let then = match (t.lang, c.name) {
        (Lang::Python, "count") => format!("`{model}.objects.filter({field}__in=rows).values(\"{field}\").annotate(n=Count(\"pk\"))`"),
        (Lang::Python, "exists") => format!("`set({model}.objects.filter({field}__in=rows).values_list(\"{field}\", flat=True))`"),
        (Lang::Python, "aggregate") => format!("`{model}.objects.filter({field}__in=rows).values(\"{field}\").annotate(...)`"),
        (Lang::Python, "first" | "last" | "latest") => format!("`.annotate(... = Subquery({model}.objects.filter({field}=OuterRef(\"pk\")) ... [:1]))` where the rows are read"),
        (Lang::Python, _) => format!("`{model}.objects.filter({field}__in=rows)`, grouped by `{field}_id`"),
        (Lang::Ruby, "count") => format!("`{model}.where({field}: ids).group(:{field}).count`"),
        (Lang::Ruby, "exists?") => format!("`{model}.where({field}: ids).distinct.pluck(:{field}).to_set`"),
        (Lang::Ruby, "sum" | "maximum" | "minimum" | "average") => format!("`{model}.where({field}: ids).group(:{field}).{}({})`", c.name, c.args.first().map_or("", |a| cx.text(*a))),
        (Lang::Ruby, _) => format!("`{model}.where({field}: ids).group_by(&:{field})`"),
        (_, "count") => format!("`->withCount('{name}')` where the rows are read"),
        (_, "exists") => format!("`->withExists('{name}')` where the rows are read"),
        (_, "sum") => format!("`->withSum('{name}', {})` where the rows are read", c.args.first().map_or("", |a| cx.text(*a))),
        _ => format!("`->with('{name}')` where the rows are read"),
    };
    Some((x, format!("one query for all of them: {then}{}", if more { ", with the same other conditions" } else { "" })))
}

/// A query on what hangs on the element, for each element.
pub fn hung(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let turn = repeats.first()?;
    turn.over?;
    let (Some(x), then) = hanging(cx, id)? else { return None };
    if !turn.bound.iter().any(|b| b == t.name(x)) || by_lots(cx, turn) || crate::find::considered(cx, turn, id) || cx.failure(id, turn) {
        return None;
    }
    let now = format!("`{}` runs {}", short(cx.text(id)), cx.per_element(id, turn));
    let mut out = cand(What::Query, id, turn, vec![size::turns(cx, turn)], Edits::default(), now, then);
    out.minor = crate::find::minor(cx, turn, id, &Query { via: Via::Repository, one: true, write: false });
    Some(out)
}

/// The query of a function that asks for one key, given by the parameters in
/// `moving`, and what would ask for many.
pub fn key_query(cx: &Cx, f: NodeId, mut moving: Vec<String>) -> Option<(NodeId, String)> {
    let t = cx.t;
    let own = moving.iter().any(|m| m == "self" || m == "this");
    // Queries that only read, not in a loop, one of them chosen by a parameter.
    let mut found = Vec::new();
    for n in t.subtree(f) {
        let q = io::query(cx, n);
        let hangs = if q.is_none() { hanging(cx, n) } else { None };
        if q.is_none() && hangs.is_none() {
            continue;
        }
        // `if stream is None: stream = …get(id)`: the callers bring it.
        let late = cx.above(n).take_while(|a| *a != f).any(|a| {
            cx.kind(a) == Kind::If && t.child(a, Role::Cond).is_some_and(|c| !t.subtree(c).contains(&n) && ["none", "null", "nil", "undefined", "isset", "empty", "blank"].iter().any(|w| cx.text(c).to_lowercase().contains(w)))
        });
        if late {
            return None;
        }
        if found.len() > 2 || q.is_some_and(|q| q.write || q.via == Via::Http) || !cx.repeats(n).is_empty() {
            return None;
        }
        found.push((n, q, hangs));
    }
    if found.is_empty() {
        return None;
    }
    let start = t.node(f).start as usize;
    // With its decorators and its comment.
    let head = cx.src[..start].rsplit('\n').skip(1).take_while(|l| l.trim_start().starts_with(['@', '#', '/', '*', '[']));
    let text = (head.collect::<Vec<_>>().join("\n") + cx.text(f)).to_lowercase().replace("cached_property", "");
    if ["cache", "memo", "remember", "||=", "singleton", "isset(", "array_key_exists", "prefetched"].iter().any(|w| text.contains(w)) {
        return None;
    }
    // What the element gives, and what the function makes of it.
    let root = |n: &String| n.split('.').next().unwrap_or("").to_owned();
    for _ in 0..2 {
        for (name, v) in cx.vars(f).iter() {
            let from = v.defs.iter().filter_map(|d| d.value).any(|v| cx.names_in(v).iter().any(|n| moving.contains(&root(n))));
            if from && !moving.contains(name) {
                moving.push(name.clone());
            }
        }
    }
    let moves = |v: NodeId| cx.names_in(v).iter().any(|n| moving.contains(&root(n))) || own && t.subtree(v).any(|n| cx.kind(n) == Kind::This || t.lang == Lang::Ruby && cx.kind(n) == Kind::Name && t.name(n) == "id" && cx.defs(n).is_empty());
    let (n, q, then) = found.into_iter().find_map(|(n, q, hangs)| match (q, hangs) {
        (Some(q), _) => {
            let key = io::chosen(cx, n, &q, &moves)?;
            Some((n, q, crate::batch::batch(cx, n, &q, Some(&key), None)?))
        }
        (None, Some((x, then))) if x.map_or(own, moves) => Some((n, Query { via: Via::Repository, one: true, write: false }, then)),
        _ => None,
    })?;
    let whole = Repeat { node: f, over: None, body: vec![t.subtree(f)], bound: vec![] };
    crate::find::minor(cx, &whole, n, &q).is_none().then_some((n, then))
}

fn params<'a>(cx: &Cx<'a>, f: NodeId) -> Vec<&'a str> {
    let t = cx.t;
    t.with_role(f, Role::Param).map(|p| t.name(p)).filter(|p| !matches!(*p, "self" | "cls")).collect()
}

/// A function that asks for one key: any loop that calls it asks once per turn.
#[derive(Clone, Debug)]
pub struct Ask {
    /// The parameter that gives the key; `None` for the object itself.
    pub param: Option<usize>,
    pub class: String,
    /// Read without a call.
    pub property: bool,
    pub query: String,
    pub then: String,
    pub place: String,
}

/// What a function does with the database.
#[derive(Clone, Debug)]
pub enum Does {
    Asks(Ask),
    /// Several writes, or queries in a loop.
    Much,
    Other,
}

fn much(cx: &Cx, f: NodeId) -> bool {
    let writes = |n: NodeId| {
        cx.called(n).is_some_and(|c| c.recv.is_some() && crate::find::WRITES.contains(&c.name) || words(c.name).iter().any(|w| matches!(w.as_str(), "bulk" | "chunked")))
    };
    let mut n = 0;
    for x in cx.t.subtree(f).filter(|x| cx.kind(*x) == Kind::Call) {
        let (w, q) = (writes(x), io::query(cx, x).is_some());
        n += w as usize;
        if n > 1 || (w || q) && !cx.repeats(x).is_empty() {
            return true;
        }
    }
    false
}

/// The functions of a file, by name.
pub fn asks(cx: &Cx, path: &str) -> Vec<(String, Does)> {
    let t = cx.t;
    let mut out = Vec::new();
    for f in t.functions().filter(|f| !cx.lambda(*f) && !t.node(*f).is(flag::DECLARATION)) {
        let plain = t.name(f).rsplit('.').next().unwrap_or("").to_owned();
        let class = cx.above(f).find(|a| cx.kind(*a) == Kind::Class).map_or(String::new(), |c| t.name(c).to_owned());
        let ask = |param, moving: &str| {
            let (n, then) = key_query(cx, f, vec![moving.to_owned()])?;
            let start = t.node(f).start as usize;
            let property = t.lang == Lang::Ruby || cx.text(f).trim_start().starts_with('@') && cx.text(f).contains("property") || cx.src[..start].trim_end().ends_with("property");
            Some(Ask { param, class: class.clone(), property, query: short(cx.text(n)), then, place: format!("{path}:{}", cx.line(t.node(n).start)) })
        };
        let one = if words(&plain).len() < 2 {
            None
        } else {
            let own = if class.is_empty() { None } else { ask(None, if t.lang == Lang::Python { "self" } else { "this" }) };
            own.or_else(|| params(cx, f).iter().enumerate().find_map(|(i, p)| ask(Some(i), p)))
        };
        let does = match one {
            _ if much(cx, f) => Does::Much,
            Some(a) => Does::Asks(a),
            None => Does::Other,
        };
        out.push((plain, does));
    }
    out
}

/// Does the value come from the element of the turn?
fn moves(cx: &Cx, v: NodeId, turn: &Repeat) -> bool {
    !cx.stable(v, turn) && crate::find::ready(cx, v, turn, 0) && {
        let within = |d: NodeId| turn.body.iter().any(|b| b.contains(&d));
        cx.t.subtree(v).filter(|n| cx.kind(*n) == Kind::Name).any(|n| turn.bound.iter().any(|b| b == cx.t.name(n)) || cx.defs(n).iter().any(|d| within(d.node)))
    }
}

/// A loop calls a function that runs one query for one key.
pub fn through(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let c = cx.called(id)?;
    let turn = repeats.first()?;
    turn.over?;
    if c.args.is_empty() || by_lots(cx, turn) || c.args.iter().all(|a| cx.stable(*a, turn)) || crate::find::considered(cx, turn, id) || cx.failure(id, turn) {
        return None;
    }
    let own = c.recv.is_none_or(|r| matches!(cx.text(r), "self" | "this" | "$this" | "cls" | "static"));
    let mut named = t.functions().filter(|f| t.name(*f).rsplit('.').next() == Some(c.name) && !cx.lambda(*f) && !t.node(*f).is(flag::DECLARATION));
    let (query, then) = match (named.next(), named.next()) {
        (Some(f), None) if own => {
            if t.subtree(f).contains(&id) {
                return None;
            }
            let moving = params(cx, f).iter().zip(&c.args).filter(|(_, a)| moves(cx, **a, turn)).map(|(p, _)| (*p).to_owned()).collect();
            let (n, then) = key_query(cx, f, moving)?;
            (format!("`{}` (line {})", short(cx.text(n)), cx.line(t.node(n).start)), then)
        }
        (None, _) | (Some(_), None) => {
            // The only function of this name in the project.
            let a = cx.project?.asks.get(c.name)?.as_ref()?;
            let mut moving = c.args.iter().enumerate().filter(|(_, a)| !cx.stable(**a, turn));
            let ((at, arg), None) = (moving.next()?, moving.next()) else { return None };
            if Some(at) != a.param || matches!(cx.kind(*arg), Kind::NamedArg | Kind::Map | Kind::Function) || !moves(cx, *arg, turn) {
                return None;
            }
            (format!("`{}` ({})", a.query, a.place), a.then.clone())
        }
        _ => return None,
    };
    Some(behind(cx, id, turn, &query, then))
}

fn behind(cx: &Cx, id: NodeId, turn: &Repeat, query: &str, then: String) -> Cand {
    let now = format!("`{}` runs {query} {}", short(cx.text(id)), cx.per_element(id, turn));
    let mut out = cand(What::Query, id, turn, vec![size::turns(cx, turn)], Edits::default(), now, then);
    out.through = Some(id);
    out.minor = crate::find::minor(cx, turn, id, &Query { via: Via::Repository, one: true, write: false });
    out
}

/// `for check in checks: check.last_ping()`, where the method asks for the
/// rows of its object.
pub fn method(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    let known = cx.project?;
    let turn = repeats.first()?;
    let over = turn.over?;
    let (x, name, read) = match cx.called(id) {
        Some(c) => (c.recv?, c.name, false),
        None if cx.kind(id) == Kind::Member && !matches!(t.node(id).role, Role::Callee | Role::Target) => (t.child(id, Role::Object)?, t.name(id), true),
        None => return None,
    };
    if cx.kind(x) != Kind::Name || !turn.bound.iter().any(|b| b == t.name(x)) || cx.failure(id, turn) {
        return None;
    }
    let a = known.asks.get(name)?.as_ref().filter(|a| a.param.is_none() && (a.property || !read))?;
    if known.loaded.contains(name) || by_lots(cx, turn) || crate::find::considered(cx, turn, id) {
        return None;
    }
    // Rows of another model have their own method, or a column of that name.
    let model = walked(cx, over, 0).map(|w| w.1).or_else(|| root(cx, over, 0));
    if read && model.is_none() {
        return None;
    }
    if let Some(model) = model {
        if model != a.class && !known.above(&model).iter().any(|b| b.rsplit([':', '\\', '.']).next() == Some(&a.class)) {
            return None;
        }
    }
    Some(behind(cx, id, turn, &format!("`{}` ({})", a.query, a.place), a.then.clone()))
}

/// Requests that wait for one another without needing to.
pub fn wait(cx: &Cx, id: NodeId, repeats: &[Repeat]) -> Option<Cand> {
    let t = cx.t;
    if !matches!(t.lang, Lang::JavaScript | Lang::TypeScript) || cx.kind(id) != Kind::Unary || t.node(id).op != Op::Await {
        return None;
    }
    let turn = repeats.first()?;
    let over = turn.over?;
    let head = &cx.src[t.node(turn.node).start as usize..];
    if cx.kind(turn.node) != Kind::Loop || t.node(turn.node).op != Op::ForEach || head.starts_with("for await") || steps(cx, turn) || leaves(cx, turn) {
        return None;
    }
    let body = t.child(turn.node, Role::Body)?;
    let awaits: Vec<NodeId> = t.subtree(body).filter(|n| cx.kind(*n) == Kind::Unary && t.node(*n).op == Op::Await).collect();
    if awaits.first() != Some(&id) || !cx.text(body).starts_with('{') {
        return None;
    }
    // A request seen as such, here or in the function of this file it calls.
    let http = |n: NodeId| io::query(cx, n).is_some_and(|q| q.via == Via::Http);
    let asks = awaits.iter().any(|a| {
        t.child(*a, Role::Value).is_some_and(|v| {
            http(v)
                || cx.called(v).is_some_and(|c| {
                    c.recv.is_none_or(|r| cx.kind(r) == Kind::This) && t.functions().filter(|f| t.name(*f) == c.name).any(|f| t.subtree(f).any(http))
                })
        })
    });
    if !asks {
        return None;
    }
    // `add(zip, file)`: what each turn writes to.
    let kept = |v: NodeId| {
        cx.kind(v) == Kind::Name && cx.stable(v, turn) && {
            let w = words(t.name(v));
            w.iter().any(|w| matches!(w.as_str(), "writer" | "stream" | "zip" | "used" | "seen" | "state" | "buffer" | "out" | "output" | "tx" | "trx")) || cx.defs(v).iter().any(|d| d.value.is_some_and(|v| cx.text(v).starts_with("new ")))
        }
    };
    if t.subtree(body).filter_map(|n| cx.called(n)).any(|c| c.args.iter().any(|a| kept(*a))) {
        return None;
    }
    // Nothing one turn leaves for the next, and no order to keep.
    for v in t.subtree(body) {
        let changed = match cx.kind(v) {
            Kind::Assign => t.child(v, Role::Target).and_then(|x| cx.place(x)),
            // A call made for its effect keeps the order of the turns.
            Kind::Call if matches!(cx.kind(cx.up[v as usize]), Kind::Block) => {
                let Some(c) = cx.called(v) else { return None };
                match c.recv.map(|r| cx.place(r)) {
                    Some(Some(p)) if matches!(p.split('.').next(), Some("console" | "log" | "logger")) => None,
                    Some(Some(p)) => Some(p),
                    _ => return None,
                }
            }
            _ => None,
        };
        if let Some(p) = changed {
            let root = p.split('.').next().unwrap_or("");
            let local = t.subtree(body).any(|n| cx.kind(n) == Kind::Let && t.with_role(n, Role::Target).any(|x| cx.names_in(x).iter().any(|y| y == root)));
            if !local {
                return None;
            }
        }
    }
    let target = t.child(turn.node, Role::Target)?;
    let mut edits = Edits::default();
    let (a, b, e) = (t.node(turn.node).start as usize, t.node(body).start as usize, t.node(turn.node).end as usize);
    edits.span(a, b, format!("await Promise.all(Array.from({}, async ({}) => ", cx.text(over), cx.text(target)));
    edits.span(e, e, "));");
    Some(cand(
        What::Wait,
        id,
        turn,
        vec![size::turns(cx, turn)],
        edits,
        format!("each element of `{}` waits for the request of the one before: `{}`", short(cx.text(over)), short(cx.text(id))),
        "all the requests at once wait for the slowest only, if the service takes that many".into(),
    ))
}
