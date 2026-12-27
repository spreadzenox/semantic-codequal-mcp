//! Loops nobody wrote: a framework calls a method for each row it shows. The
//! method looks innocent, and no linter of one file says otherwise.
use crate::facts::Cx;
use crate::io::chain;
use crate::size::{short, words};
use crate::trips::{hanging, key_query};
use crate::Calls;
use sci_uast::{Kind, Lang, NodeId, Role, Tree};

pub struct Frame {
    /// The query, or the relation read.
    pub at: NodeId,
    pub method: NodeId,
    pub relation: bool,
    pub now: String,
    pub then: String,
    /// How many rows are shown, and why.
    pub rows: f64,
    pub why: String,
}

/// Classes that a file uses to show many rows: `RowSerializer(rows, many=True)`.
pub fn listed(tree: &Tree, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let text = |n: NodeId| source.get(tree.node(n).start as usize..tree.node(n).end as usize).unwrap_or("");
    let last = |s: &str| s.rsplit(['.', '\\', ':']).next().unwrap_or(s).to_owned();
    for n in 0..tree.nodes.len() as NodeId {
        match (tree.lang, tree.node(n).kind) {
            (Lang::Python, Kind::Call) => {
                let many = tree.with_role(n, Role::Arg).any(|a| tree.node(a).kind == Kind::NamedArg && tree.name(a) == "many" && text(a).ends_with("True"));
                out.extend(tree.child(n, Role::Callee).filter(|_| many).map(|c| last(tree.name(c))));
            }
            (Lang::Python, Kind::Class) => {
                let shows = tree.with_role(n, Role::Base).any(|b| ["ModelViewSet", "ListAPIView", "ListCreateAPIView", "ListModelMixin"].iter().any(|v| text(b).contains(v)));
                let Some(body) = tree.child(n, Role::Body).filter(|_| shows) else { continue };
                out.extend(field(tree, body, "serializer_class").map(|v| last(text(v))));
            }
            (Lang::Php, Kind::Call) => {
                let c = tree.child(n, Role::Callee).filter(|c| tree.name(*c) == "collection");
                out.extend(c.and_then(|c| tree.child(c, Role::Object)).map(|o| last(tree.name(o))));
            }
            (Lang::Ruby, Kind::NamedArg) if tree.name(n) == "each_serializer" => out.extend(tree.child(n, Role::Value).map(|v| last(text(v)))),
            _ => {}
        }
    }
    out
}

fn field(tree: &Tree, body: NodeId, name: &str) -> Option<NodeId> {
    tree.children(body).filter(|s| matches!(tree.node(*s).kind, Kind::Let | Kind::Assign)).find(|s| tree.child(*s, Role::Target).is_some_and(|x| tree.name(x) == name)).and_then(|s| tree.child(s, Role::Value))
}

/// The lines right above, where decorators and comments stand.
pub fn above<'a>(cx: &Cx<'a>, f: NodeId) -> String {
    let start = cx.t.node(f).start as usize;
    let head = cx.src[..start].rsplit('\n').skip(1).take_while(|l| l.trim_start().starts_with(['@', '#', '/', '*', '[', ')']));
    head.collect::<Vec<_>>().join("\n")
}

/// The model whose rows a class shows.
fn shown(cx: &Cx, class: NodeId, body: NodeId) -> Option<String> {
    let t = cx.t;
    let last = |s: &str| s.rsplit(['.', '\\']).next().unwrap_or(s).trim().to_owned();
    if t.lang == Lang::Php {
        let n = t.name(class);
        return n.strip_suffix("Resource").map(str::to_owned);
    }
    let meta = t.children(body).find(|c| cx.kind(*c) == Kind::Class && t.name(*c) == "Meta").and_then(|m| t.child(m, Role::Body));
    if let Some(v) = meta.and_then(|b| field(t, b, "model")) {
        return Some(last(cx.text(v)));
    }
    let head = above(cx, class) + cx.text(class).split("class ").next().unwrap_or("");
    let given = head.split_once("register(").map(|(_, r)| last(r.split([',', ')']).next().unwrap_or("")));
    given.or_else(|| {
        let call = format!(", {}", t.name(class));
        let line = cx.src.lines().find(|l| l.contains("site.register(") && l.contains(&call))?;
        Some(last(line.split_once("register(")?.1.split([',', ')']).next()?))
    })
}

/// What asks once, where the rows are read.
fn once(cx: &Cx, n: NodeId, name: &str) -> String {
    let names = chain(cx, n);
    let end = names.last().map_or("", String::as_str);
    let some = names.iter().any(|x| matches!(x.as_str(), "filter" | "exclude" | "where"));
    // `$this->expenses()->sum(…)` has no name before the relation.
    let at = usize::from(cx.t.lang != Lang::Php || names.len() > 2);
    let rows = names.get(at).filter(|x| *x != "objects").map_or("...", String::as_str);
    // `get(guid=obj.guid)`: the key is not always the primary one.
    let key = cx.t.subtree(n).filter(|a| cx.kind(*a) == Kind::NamedArg).find_map(|a| {
        let v = cx.t.child(a, Role::Value)?;
        (cx.kind(v) == Kind::Member && cx.t.child(v, Role::Object).is_some_and(|o| cx.kind(o) == Kind::Name)).then(|| cx.t.name(v))
    });
    let key = key.map_or("pk", |k| if k == "id" { "pk" } else { k });
    match (cx.t.lang, end) {
        (Lang::Python, "count") => format!("`.annotate({name}=Count(\"{rows}\"{}))` on the rows shown", if some { ", filter=Q(...)" } else { "" }),
        (Lang::Python, "exists") => format!("`.annotate({name}=Exists(... OuterRef(\"{key}\")))` on the rows shown"),
        (Lang::Python, "first" | "last" | "latest" | "get") => format!("`.annotate({name}=Subquery(... OuterRef(\"{key}\") ...[:1]))`, or a `Prefetch`, on the rows shown"),
        (Lang::Python, "aggregate") => format!("`.annotate({name}=...)` with the same sum on the rows shown"),
        (Lang::Php, "count") => format!("`->withCount('{rows}')` on the rows shown"),
        (Lang::Php, "exists") => format!("`->withExists('{rows}')` on the rows shown"),
        (Lang::Php, "sum") => format!("`->withSum('{rows}', ...)` on the rows shown"),
        (Lang::TypeScript | Lang::JavaScript, _) => "a `DataLoader` asks once for all the parents".into(),
        _ if rows != "..." => format!("load `{rows}` with the rows shown"),
        _ => "one query for all the rows shown".into(),
    }
}

/// `obj.project.name`, where nothing loads the projects.
fn far(cx: &Cx, f: NodeId, x: &str, model: &str, known: &Calls) -> Option<NodeId> {
    let t = cx.t;
    t.subtree(f).find(|n| {
        let object = t.child(*n, Role::Object);
        let own = object.is_some_and(|o| if x == "this" { cx.kind(o) == Kind::This } else { cx.kind(o) == Kind::Name && t.name(o) == x });
        cx.kind(*n) == Kind::Member && own && t.node(*n).role == Role::Object && {
            let name = t.name(*n);
            // The key of the row stands in the row.
            let next = t.name(cx.up[*n as usize]);
            known.relations.get(&(model.to_owned(), name.to_owned())) == Some(&false) && !known.loaded.contains(name) && !matches!(next, "id" | "pk")
        }
    })
}

pub fn frames(cx: &Cx) -> Vec<Frame> {
    let t = cx.t;
    let Some(known) = cx.project else { return Vec::new() };
    let mut out = Vec::new();
    let resolvers = matches!(t.lang, Lang::TypeScript) && (cx.src.contains("ResolveField") || cx.src.contains("FieldResolver"));
    if resolvers {
        // One decision for the file: a loader.
        let mut all = t.functions().filter_map(|f| resolver(cx, f, known));
        if let Some(mut one) = all.next() {
            let more: Vec<String> = all.map(|f| format!("`{}`", t.name(f.method).rsplit('.').next().unwrap_or(""))).collect();
            if !more.is_empty() {
                one.now += &format!("; so do {}", more.join(", "));
            }
            out.push(one);
        }
    }
    if !matches!(t.lang, Lang::Python | Lang::Php | Lang::Ruby) {
        return out;
    }
    for class in (0..t.nodes.len() as NodeId).filter(|n| cx.kind(*n) == Kind::Class) {
        let Some(body) = t.child(class, Role::Body) else { continue };
        let bases: Vec<&str> = t.with_role(class, Role::Base).map(|b| cx.text(b)).collect();
        let name = t.name(class);
        out.extend(appended(cx, class, body));
        let has = |w: &str| bases.iter().any(|b| b.contains(w));
        let admin = t.lang == Lang::Python && bases.iter().any(|b| b.ends_with("Admin")) && !cx.text(class).contains("list_select_related");
        let shows = if admin { field(t, body, "list_display").map(|v| cx.text(v)) } else { None };
        let serial = known.listed.contains(name) && if t.lang == Lang::Php { has("JsonResource") || has("Resource") } else { has("Serializer") };
        if shows.is_none() && !serial {
            continue;
        }
        let model = shown(cx, class, body);
        if let Some(one) = nested(cx, class, body, model.as_deref(), known).filter(|_| serial) {
            out.push(one);
            continue;
        }
        let (mut first, mut more): (Option<Frame>, Vec<String>) = (None, Vec::new());
        for f in t.children(body).filter(|c| cx.kind(*c) == Kind::Function) {
            let method = t.name(f).rsplit('.').next().unwrap_or("");
            let x = match t.lang {
                Lang::Python => {
                    let used = shows.map_or_else(|| method.strip_prefix("get_").is_some_and(|x| field(t, body, x).is_some_and(|v| cx.text(v).contains("SerializerMethodField"))), |s| s.contains(&format!("'{method}'")) || s.contains(&format!("\"{method}\"")));
                    let Some(p) = t.with_role(f, Role::Param).nth(1).filter(|_| used) else { continue };
                    t.name(p)
                }
                Lang::Php if method == "toArray" => "this",
                Lang::Ruby => "object",
                _ => continue,
            };
            // The author reads what was loaded, when it was.
            if cx.text(f).contains("prefetched") {
                continue;
            }
            let plain = method.strip_prefix("get_").unwrap_or(method);
            let query = key_query(cx, f, vec![x.to_owned()]).map(|q| q.0).or_else(|| t.subtree(f).find(|n| t.lang == Lang::Php && hanging(cx, *n).is_some_and(|(o, _)| o.is_some_and(|o| cx.kind(o) == Kind::This))));
            let asks = query.filter(|n| {
                // `obj.items.count()` reads what a prefetch brought.
                let names = chain(cx, *n);
                let plain = !names.iter().any(|x| matches!(x.as_str(), "filter" | "exclude" | "objects" | "where" | "order_by" | "first" | "last"));
                !(plain && names.iter().any(|x| known.loaded.contains(x)))
            });
            let far = if asks.is_none() { model.as_ref().and_then(|m| far(cx, f, x, m, known)) } else { None };
            let Some(at) = asks.or(far).filter(|_| !known.loaded.contains(plain)) else { continue };
            if first.is_some() {
                more.push(format!("`{method}`"));
                continue;
            }
            let text = short(cx.text(at));
            let then = if far.is_some() {
                let how = if t.lang == Lang::Python { format!(".select_related(\"{}\")", t.name(at)) } else { format!("->with('{}')", t.name(at)) };
                format!("`{how}` loads them all with the rows shown")
            } else {
                once(cx, at, plain)
            };
            first = Some(Frame {
                at,
                method: f,
                relation: far.is_some(),
                now: format!("`{name}.{method}` runs for each row of the list, and `{text}` asks the database each time"),
                then,
                rows: if admin { field(t, body, "list_per_page").and_then(|v| cx.text(v).parse().ok()).unwrap_or(100.0) } else { known.page.map_or(50.0, f64::from) },
                why: if admin { "the admin shows 100 rows a page".into() } else { format!("`{name}` shows lists") },
            });
        }
        if let Some(mut one) = first {
            if !more.is_empty() {
                one.now += &format!("; so do {}", more.join(", "));
            }
            out.push(one);
        }
    }
    out
}

/// `owner = UserSerializer()`: one owner read per row, where nothing loads them.
fn nested(cx: &Cx, class: NodeId, body: NodeId, model: Option<&str>, known: &Calls) -> Option<Frame> {
    let t = cx.t;
    if known.computed {
        return None;
    }
    let name = t.name(class);
    let mut found: Vec<(NodeId, String, bool)> = Vec::new();
    if t.lang == Lang::Python {
        for s in t.children(body).filter(|s| matches!(cx.kind(*s), Kind::Let | Kind::Assign)) {
            let (Some(x), Some(v)) = (t.child(s, Role::Target), t.child(s, Role::Value)) else { continue };
            let Some(c) = cx.called(v) else { continue };
            let text = cx.text(v);
            if !(c.name.ends_with("Serializer") || c.name == "StringRelatedField" || c.name == "SlugRelatedField") || text.contains("write_only") {
                continue;
            }
            let source = c.args.iter().find(|a| cx.kind(**a) == Kind::NamedArg && t.name(**a) == "source").and_then(|a| t.child(*a, Role::Value)).map(|v| t.name(v).trim_matches(['"', '\'']).to_owned());
            let source = source.unwrap_or_else(|| t.name(x).to_owned());
            let relation = source.split('.').next().unwrap_or("").trim_end_matches("_set").to_owned();
            let one = known.relations.get(&(model?.to_owned(), relation.clone()));
            if let (Some(many), false) = (one, known.loaded.contains(&relation)) {
                found.push((v, relation, *many));
            }
        }
    } else if t.lang == Lang::Php {
        // `new UserResource($this->author)`, without `whenLoaded`.
        for n in t.subtree(body) {
            let own = t.child(n, Role::Object).is_some_and(|o| cx.kind(o) == Kind::This);
            if cx.kind(n) != Kind::Member || !own || t.node(n).role == Role::Callee {
                continue;
            }
            let relation = t.name(n).to_owned();
            let sent = t.node(n).role == Role::Value && cx.kind(cx.up[n as usize]) == Kind::Entry;
            let used = sent || matches!(t.node(n).role, Role::Arg) && cx.text(cx.up[n as usize]).contains("Resource") || t.node(n).role == Role::Object;
            let guarded = cx.above(n).take(6).take_while(|a| !matches!(cx.kind(*a), Kind::Map | Kind::List | Kind::Return)).any(|a| cx.text(a).contains("whenLoaded") || cx.text(a).contains("relationLoaded"));
            // `when($this->unit()->exists(), …)` asks all the same.
            let guarded = guarded || cx.text(body).contains(&format!("{relation}()->exists"));
            let some = cx.above(n).take_while(|a| cx.kind(*a) != Kind::Function).any(|a| cx.kind(a) == Kind::If || cx.called(a).is_some_and(|c| matches!(c.name, "when" | "mergeWhen" | "unless")));
            if let (true, false, Some(many), false) = (used, guarded || some, known.relations.get(&(model?.to_owned(), relation.clone())), known.loaded.contains(&relation)) {
                found.push((n, relation, *many));
            }
        }
    }
    let (at, relation, many) = found.first()?.clone();
    let mut more: Vec<String> = found.iter().skip(1).map(|f| format!("`{}`", f.1)).filter(|f| *f != format!("`{relation}`")).collect();
    more.dedup();
    let how = match (t.lang, many) {
        (Lang::Php, _) => format!("->with('{relation}')"),
        (_, true) => format!(".prefetch_related(\"{relation}\")"),
        _ => format!(".select_related(\"{relation}\")"),
    };
    Some(Frame {
        at,
        method: class,
        relation: true,
        now: format!("`{name}` shows lists, and reads `{relation}` of each row from the database{}: no query of the project loads it with the rows", if more.is_empty() { String::new() } else { format!(", as well as {}", more.join(", ")) }),
        then: format!("`{how}` loads them all with the rows shown"),
        rows: known.page.map_or(50.0, f64::from),
        why: format!("`{name}` shows lists"),
    })
}

/// `$appends = ['total']`: the accessor runs for each row turned into JSON.
fn appended(cx: &Cx, class: NodeId, body: NodeId) -> Option<Frame> {
    let t = cx.t;
    let list = (t.lang == Lang::Php).then(|| t.children(body).find(|s| cx.text(*s).contains("$appends"))).flatten()?;
    let list = cx.text(list);
    t.children(body).filter(|c| cx.kind(*c) == Kind::Function).find_map(|f| {
        let method = t.name(f).rsplit('.').next().unwrap_or("");
        let plain = method.strip_prefix("get").and_then(|m| m.strip_suffix("Attribute")).unwrap_or(method);
        let snake = words(plain).join("_");
        if !list.contains(&format!("'{snake}'")) {
            return None;
        }
        let at = key_query(cx, f, vec!["this".into()])?.0;
        Some(Frame {
            at,
            method: f,
            relation: false,
            now: format!("`{snake}` of `{}` is added to each row turned into JSON, and `{}` asks the database each time", t.name(class), short(cx.text(at))),
            then: once(cx, at, &snake),
            rows: 50.0,
            why: "every list of these rows".into(),
        })
    })
}

/// The most rows a page has, where the project says it.
pub fn page(tree: &Tree, source: &str) -> Option<u32> {
    if tree.lang != Lang::Python {
        return None;
    }
    let at = source.find("PAGE_SIZE")? + "PAGE_SIZE".len();
    let n: String = source[at..].trim_start_matches(['"', '\'', ' ', ':', '=']).chars().take_while(char::is_ascii_digit).collect();
    n.parse().ok().filter(|n| *n > 0 && source.contains("REST_FRAMEWORK"))
}

/// `@ResolveField() author(@Parent() post)`: once per post of the answer.
fn resolver(cx: &Cx, f: NodeId, known: &Calls) -> Option<Frame> {
    let t = cx.t;
    let head = above(cx, f) + cx.text(f).split('{').next().unwrap_or("");
    if !head.contains("ResolveField") && !head.contains("FieldResolver") || cx.text(f).to_lowercase().contains("loader") {
        return None;
    }
    let p = t.with_role(f, Role::Param).find(|p| ["@Parent(", "@Root("].iter().any(|w| cx.text(*p).contains(w)))?;
    let x = t.name(p);
    let own = key_query(cx, f, vec![x.to_owned()]).map(|(n, _)| (n, short(cx.text(n))));
    let (at, query) = own.or_else(|| {
        t.subtree(f).find_map(|n| {
            let c = cx.called(n)?;
            let a = known.asks.get(c.name)?.as_ref()?;
            let arg = c.args.get(a.param?)?;
            (cx.names_in(*arg).iter().any(|n| n.split('.').next() == Some(x))).then(|| (n, format!("{}` ({})", a.query, a.place)))
        })
    })?;
    // Prisma puts the `findUnique` of one tick in one query. A test of the
    // parent before the query, most often "is it you?", stops it for the others.
    let first = t.subtree(f).any(|n| {
        let test = |c: NodeId| cx.names_in(c).iter().any(|n| n.split('.').next() == Some(x));
        cx.kind(n) == Kind::If && t.node(n).end <= t.node(at).start && t.child(n, Role::Cond).is_some_and(test)
    });
    if first || query.contains(".findUnique") {
        return None;
    }
    let method = t.name(f).rsplit('.').next().unwrap_or("");
    Some(Frame {
        at,
        method: f,
        relation: false,
        now: format!("`{method}` runs for each `{x}` of the answer, and `{query}{} asks the database each time", if query.ends_with(')') && query.contains("` (") { "" } else { "`" }),
        then: once(cx, at, method),
        rows: 50.0,
        why: "a field of the elements of a list".into(),
    })
}
