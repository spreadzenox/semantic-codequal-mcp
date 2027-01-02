//! One query for all the elements, in the words of the library that asks.
use crate::edit::{fresh, Edits};
use crate::facts::{Cx, Repeat};
use crate::io::{self, chain, Condition, Query, Via};
use sci_uast::{Kind, Lang, NodeId, Op, Role};

type Key<'k> = Option<&'k (Condition, Vec<String>)>;

/// Does the call add one row?
pub fn inserts(cx: &Cx, id: NodeId, q: &Query) -> bool {
    match cx.called(id) {
        Some(c) if q.via == Via::Sql => io::statement(cx, &c).is_some_and(|s| s.to_ascii_uppercase().starts_with("INSERT")),
        Some(c) => matches!(c.name, "create" | "Create"),
        None => false,
    }
}

/// Relations written in place have no `createMany`.
fn nested(data: &str) -> bool {
    ["connect", "create:", "createMany:"].iter().any(|w| data.contains(w))
}

/// Is the row that was added read afterwards? Many rows added at once do not
/// say which is which.
fn answers(cx: &Cx, id: NodeId) -> bool {
    let up = |n: NodeId| cx.up[n as usize];
    let mut at = id;
    while matches!(cx.kind(up(at)), Kind::Unary | Kind::Return) {
        at = up(at);
    }
    match cx.kind(up(at)) {
        Kind::Block | Kind::Function => false,
        // `_, err := db.Exec(…)`
        Kind::Assign | Kind::Let => cx.t.lang != Lang::Go,
        // `if err := db.Create(&row).Error; err != nil`
        Kind::Member => !matches!(cx.t.name(up(at)), "Error" | "catch"),
        _ => true,
    }
}

/// `a, b, c` with what stays the same after the keys.
fn with(first: String, rest: &[String]) -> String {
    std::iter::once(first).chain(rest.iter().cloned()).collect::<Vec<_>>().join(", ")
}

/// The code that asks once, put before the loop, and the lookup that replaces
/// the query. Only for a key read on the element itself.
pub fn rewrite(cx: &Cx, id: NodeId, q: &Query, key: Key, turn: &Repeat) -> Option<(String, Edits)> {
    let t = cx.t;
    let over = turn.over?;
    let c = cx.called(id)?;
    let [x] = &turn.bound[..] else { return None };
    let x = x.as_str();
    // Walked twice: it must be a value, not a stream or another query.
    if !matches!(cx.kind(cx.bare(over)), Kind::Name | Kind::Member) {
        return None;
    }
    let list = cx.text(over);
    if q.write {
        return create(cx, id, q, turn, x, list);
    }
    let (on, rest) = key?;
    let k = on.value;
    if !cx.names_in(k).iter().all(|n| n.split('.').next() == Some(x)) || t.subtree(k).any(|n| matches!(cx.kind(n), Kind::Call | Kind::Unary)) {
        return None;
    }
    // An error at the first missing row is not an error at the lookup.
    if ["DoesNotExist", "RecordNotFound"].iter().any(|e| cx.text(cx.home(id)).contains(e)) {
        return None;
    }
    let key = cx.text(k);
    let field = on.field.as_str();
    let at = cx.statement(turn.node)?;
    let recv = cx.text(c.recv?);
    let up = cx.up[id as usize];
    let whole = if cx.kind(up) == Kind::Unary && t.node(up).op == Op::Await { up } else { id };
    let alone = cx.kind(cx.up[whole as usize]) != Kind::Member;
    let base = |s: &str| fresh(cx, s, &format!("by_{}", if field == "pk" { "id" } else { field }));
    let camel = |s: &str| fresh(cx, s, "byId");
    let (line, used) = match q.via {
        Via::Django if c.name == "get" && matches!(field, "pk" | "id") && rest.is_empty() => {
            let v = base(&chain(cx, id).first()?.to_lowercase());
            (format!("{v} = {recv}.in_bulk([{key} for {x} in {list}])"), format!("{v}[{key}]"))
        }
        Via::SqlAlchemy if t.lang == Lang::Python && c.name == "get" && whole == id => {
            let (session, model) = if c.args.len() == 2 {
                (recv.to_owned(), cx.text(c.args[0]))
            } else {
                let inner = cx.called(c.recv?).filter(|i| i.name == "query" && i.args.len() == 1)?;
                (cx.text(inner.recv?).to_owned(), cx.text(inner.args[0]))
            };
            let v = base(&model.to_lowercase());
            (format!("{v} = {{row.id: row for row in {session}.query({model}).filter({model}.id.in_([{key} for {x} in {list}]))}}"), format!("{v}.get({key})"))
        }
        Via::Rails if matches!(c.name, "find" | "find_by" | "find_by!") => {
            let v = base(&recv.to_lowercase());
            let used = if c.name == "find_by" { format!("{v}[{key}]") } else { format!("{v}.fetch({key})") };
            let keys = if key == x { list.to_owned() } else { format!("{list}.map {{ |{x}| {key} }}") };
            (format!("{v} = {recv}.where({}).index_by(&:{field})", with(format!("{field}: {keys}"), rest)), used)
        }
        Via::Eloquent if c.name == "find" => {
            let v = camel(&recv.to_lowercase());
            let x = x.trim_start_matches('$');
            (format!("{v} = {recv}::whereIn('id', collect({list})->map(fn (${x}) => {key}))->get()->keyBy('id');"), format!("{v}->get({key})"))
        }
        Via::Prisma if c.name == "findUnique" && whole != id && alone && !field.contains('_') => {
            let [arg] = c.args[..] else { return None };
            let mut more = String::new();
            for e in t.children(arg) {
                match t.name(e) {
                    "where" => {}
                    "include" => more = format!(", {}", cx.text(e)),
                    _ => return None,
                }
            }
            let v = camel(recv);
            (
                format!("const {v} = new Map((await {recv}.findMany({{ where: {{ {} }}{more} }})).map((row) => [row.{field}, row]));", with(format!("{field}: {{ in: {list}.map(({x}) => {key}) }}"), rest)),
                format!("({v}.get({key}) ?? null)"),
            )
        }
        Via::Mongoose if c.name == "findById" && c.args.len() == 1 && whole != id && alone => {
            let v = camel(&recv.to_lowercase());
            (
                format!("const {v} = new Map((await {recv}.find({{ _id: {{ $in: {list}.map(({x}) => {key}) }} }})).map((row) => [String(row._id), row]));"),
                format!("({v}.get(String({key})) ?? null)"),
            )
        }
        Via::Ef if whole != id && rest.is_empty() && matches!(c.name, "FirstOrDefaultAsync" | "FindAsync" | "SingleOrDefaultAsync") => {
            let row = field.split('.').next()?;
            let v = camel(recv);
            let keys = fresh(cx, x, "keys");
            (
                format!("var {keys} = {list}.Select({x} => {key}).ToList();\nvar {v} = await {recv}.Where({row} => {keys}.Contains({field})).ToDictionaryAsync({row} => {field});"),
                format!("{v}.GetValueOrDefault({key})"),
            )
        }
        _ => return None,
    };
    let mut edits = Edits::default();
    edits.before(cx, at, &line);
    edits.replace(cx, whole, used);
    Some((line.split_once(" = ").map_or(line.clone(), |(_, q)| q.trim_end_matches(';').to_owned()), edits))
}

/// `for x in xs: M.objects.create(…)`, and nothing else in the loop.
fn create(cx: &Cx, id: NodeId, q: &Query, turn: &Repeat, x: &str, list: &str) -> Option<(String, Edits)> {
    let t = cx.t;
    let c = cx.called(id)?;
    if c.name != "create" || cx.kind(turn.node) != Kind::Loop {
        return None;
    }
    let body: Vec<NodeId> = t.children(t.child(turn.node, Role::Body)?).collect();
    let [only] = body[..] else { return None };
    let whole = if t.node(only).op == Op::Await { t.child(only, Role::Value)? } else { only };
    (whole == id).then_some(())?;
    let line = match q.via {
        Via::Django => {
            let m = cx.text(id).split(".objects").next()?;
            let open = cx.text(id).find('(')?;
            format!("{m}.objects.bulk_create([{m}{} for {x} in {list}])", &cx.text(id)[open..])
        }
        Via::Prisma if only != id => {
            let [arg] = c.args[..] else { return None };
            let mut entries = t.children(arg);
            let (Some(data), None) = (entries.next(), entries.next()) else { return None };
            let v = t.child(data, Role::Value).filter(|v| t.name(data) == "data" && !nested(cx.text(*v)))?;
            format!("await {}.createMany({{ data: {list}.map(({x}) => ({})) }});", cx.text(c.recv?), cx.text(v))
        }
        _ => return None,
    };
    let mut edits = Edits::default();
    edits.replace(cx, turn.node, line.clone());
    Some((line, edits))
}

/// The same in words, when the change does not hold in one place.
pub fn batch(cx: &Cx, id: NodeId, q: &Query, key: Key, turn: Option<&Repeat>) -> Option<String> {
    let t = cx.t;
    let c = cx.called(id)?;
    let model = chain(cx, id).into_iter().next().unwrap_or_default();
    if q.write {
        if answers(cx, id) || q.via == Via::Prisma && nested(cx.text(id)) {
            return None;
        }
        let many = match q.via {
            Via::Django => format!("`{model}.objects.bulk_create([...])`"),
            Via::Prisma => format!("`{}.createMany({{ data: [...] }})`", cx.text(c.recv?)),
            Via::Gorm => "`Create(&rows)` with the slice of rows".into(),
            Via::Builder => "one query with many rows".into(),
            Via::Sql if t.lang == Lang::Python => format!("`{}.executemany(sql, rows)`", cx.text(c.recv?)),
            Via::Sql => "one `INSERT` with many rows".into(),
            _ => return None,
        };
        return Some(format!("one trip for all of them: {many}"));
    }
    let (on, rest) = key?;
    let (field, k) = (on.field.as_str(), cx.text(on.value));
    let list = turn.filter(|r| r.bound.len() == 1).and_then(|r| r.over).map(|o| cx.text(o));
    let x = turn.and_then(|r| r.bound.first()).map(String::as_str);
    let keys = |each: &dyn Fn(&str, &str) -> String| match (list, x) {
        (Some(l), Some(x)) if k == x => l.to_owned(),
        (Some(l), Some(x)) if cx.names_in(on.value).iter().all(|n| n.split('.').next() == Some(x)) => each(l, x),
        _ => "keys".into(),
    };
    let js = |l: &str, x: &str| format!("{l}.map(({x}) => {k})");
    let py = |l: &str, x: &str| format!("[{k} for {x} in {l}]");
    let line = match q.via {
        Via::Django => {
            let m = cx.text(id);
            let m = &m[..m.find(".objects")?];
            let rows = format!("{m}.objects.filter({})", with(format!("{field}__in={}", keys(&py)), rest));
            match c.name {
                "get" if matches!(field, "pk" | "id") && rest.is_empty() => format!("{m}.objects.in_bulk({})", keys(&py)),
                "count" => format!("{rows}.values(\"{field}\").annotate(n=Count(\"pk\"))"),
                "exists" => format!("set({rows}.values_list(\"{field}\", flat=True))"),
                "last" | "latest" => return Some(format!("one query for all of them: `{rows}` in the same order, one row kept for each `{field}`")),
                "first" if cx.text(id).contains("order_by") => return Some(format!("one query for all of them: `{rows}` in the same order, one row kept for each `{field}`")),
                _ => rows,
            }
        }
        Via::SqlAlchemy => {
            let column = if field == "id" { format!("{}.id", c.args.first().filter(|_| c.args.len() == 2).map_or("Model", |m| cx.text(*m))) } else { field.to_owned() };
            format!("filter({})", with(format!("{column}.in_({})", keys(&py)), rest))
        }
        Via::Rails => {
            let rows = format!("{}.where({})", cx.text(c.recv?), with(format!("{field}: {}", keys(&|l, x| format!("{l}.map {{ |{x}| {k} }}"))), rest));
            // What the code does with the rows of one key.
            let p = cx.up[id as usize];
            let next = if cx.kind(p) == Kind::Member { t.name(p) } else { "" };
            let call = cx.up[p as usize];
            match next {
                "count" | "size" => format!("{rows}.group(:{field}).count"),
                "sum" | "maximum" | "minimum" | "average" => format!("{rows}.group(:{field}).{next}({})", cx.called(call).and_then(|c| c.args.first().copied()).map_or("", |a| cx.text(a))),
                "exists?" | "any?" => format!("{rows}.pluck(:{field}).to_set"),
                "first" | "take" | "last" => format!("{rows}.index_by(&:{field})"),
                "update_all" | "delete_all" | "destroy_all" | "where" | "not" | "or" | "joins" | "first_or_create" | "first_or_initialize" | "find_or_create_by" => return None,
                _ => format!("{rows}.{}(&:{field})", if q.one { "index_by" } else { "group_by" }),
            }
        }
        Via::Eloquent => {
            let line = match c.name {
                "count" => format!("{model}::whereIn('{field}', $keys)->selectRaw('{field}, count(*) as n')->groupBy('{field}')->pluck('n', '{field}')"),
                "exists" => format!("{model}::whereIn('{field}', $keys)->distinct()->pluck('{field}')"),
                _ => format!("{model}::whereIn('{field}', $keys)->get()->{}('{field}')", if q.one { "keyBy" } else { "groupBy" }),
            };
            let more = !rest.is_empty() || chain(cx, id).iter().filter(|n| n.starts_with("where")).count() > 1;
            return Some(format!("one query for all of them: `{line}`{}", if more { ", with the same other conditions" } else { "" }));
        }
        Via::Prisma => {
            let chosen = with(format!("{field}: {{ in: {} }}", keys(&js)), rest);
            let recv = cx.text(c.recv?);
            if c.name == "count" {
                format!("{recv}.groupBy({{ by: ['{field}'], where: {{ {chosen} }}, _count: true }})")
            } else {
                format!("{recv}.findMany({{ where: {{ {chosen} }} }})")
            }
        }
        Via::Mongoose => format!("{}.find({{ {} }})", cx.text(c.recv?), with(format!("{field}: {{ $in: {} }}", keys(&js)), rest)),
        Via::Sequelize => format!("{}.findAll({{ where: {{ {} }} }})", cx.text(c.recv?), with(format!("{field}: {}", keys(&js)), rest)),
        Via::Ef => {
            let row = field.split('.').next()?;
            let mut all = rest.clone();
            all.push(format!("keys.Contains({field})"));
            format!("{}.Where({row} => {})", cx.text(c.recv?), all.join(" && "))
        }
        Via::Gorm => format!("Where(\"{field} IN ?\", keys).Find(&rows)"),
        Via::Sql => {
            let upper = io::statement(cx, &c)?.to_ascii_uppercase();
            if !(upper.starts_with("SELECT") && upper.contains("WHERE")) {
                return None;
            }
            return Some("one query for all of them: `WHERE ... IN (...)` with all the keys".into());
        }
        Via::Repository => {
            let recv = cx.text(c.recv?);
            if t.lang == Lang::TypeScript && c.args.first().is_some_and(|a| cx.kind(*a) == Kind::Map) {
                format!("{recv}.findBy({{ {} }})", with(format!("{field}: In({})", keys(&js)), rest))
            } else {
                return Some(format!("one query for all of them, behind `{recv}`: `WHERE {field} IN (...)`"));
            }
        }
        Via::Builder => return Some(format!("one query for all of them: `WHERE {field} IN (...)` with all the keys")),
        Via::Http => return None,
    };
    Some(format!("one query for all of them: `{line}`"))
}
