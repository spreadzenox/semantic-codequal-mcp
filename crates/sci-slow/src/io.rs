//! Calls that leave the process: queries and requests.
use crate::facts::{Cx, How};
use sci_uast::{Kind, Lang, NodeId, Op, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Django,
    SqlAlchemy,
    Rails,
    Eloquent,
    Prisma,
    Mongoose,
    Sequelize,
    Ef,
    Gorm,
    /// An object that reads one table, whatever is behind it.
    Repository,
    /// A builder of the library: the chain sends the query at its end.
    Builder,
    /// Text in SQL.
    Sql,
    Http,
}

#[derive(Clone, Copy, Debug)]
pub struct Query {
    pub via: Via,
    /// Answers with one row at most, or changes one.
    pub one: bool,
    pub write: bool,
}

/// One equality that chooses the rows.
#[derive(Clone, Debug)]
pub struct Condition {
    pub field: String,
    pub value: NodeId,
    pub text: String,
}

/// `userRepository`, `_order_repo`.
fn repository(name: &str) -> bool {
    crate::size::words(name).last().is_some_and(|w| matches!(w.as_str(), "repository" | "repo" | "dao"))
}

/// Does `id` give the rows of a query?
pub fn rows(cx: &Cx, id: NodeId) -> bool {
    let Some(c) = cx.called(id) else { return false };
    let names = chain(cx, id);
    let from = |w: &str| names.iter().any(|n| n == w);
    match cx.t.lang {
        Lang::Python => {
            let lazy = matches!(c.name, "filter" | "all" | "exclude" | "order_by" | "values" | "values_list" | "select_related" | "prefetch_related" | "distinct" | "annotate" | "only" | "defer" | "iterator");
            names.len() > 1 && c.recv.is_some() && (from("objects") && lazy && !from("get") || c.name == "iterator" && c.args.len() < 2 || c.name == "all" && (from("query") || from("scalars")))
        }
        Lang::Ruby => {
            let of = names.first().is_some_and(|n| model(cx, n));
            of && names.len() > 1 && names[1..].iter().all(|n| matches!(n.as_str(), "all" | "where" | "not" | "order" | "joins" | "left_joins" | "includes" | "preload" | "distinct" | "select" | "limit" | "pluck" | "group" | "having" | "references" | "or" | "uniq" | "compact"))
                || c.name == "pluck"
        }
        Lang::Php => matches!(c.name, "get" | "cursor" | "lazy" | "lazyById") && c.args.is_empty() && c.recv.is_some() || c.name == "pluck" && cx.called(c.recv.unwrap_or(id)).is_some(),
        Lang::TypeScript | Lang::JavaScript => {
            c.recv.is_some_and(|r| repository(cx.t.name(r))) && matches!(c.name, "find" | "findBy" | "findAll")
        }
        // `findByEmail` gives one or many: its name does not say.
        Lang::Java | Lang::Kotlin => {
            c.recv.is_some_and(|r| repository(cx.t.name(r))) && ["findAll", "getAll", "loadAll", "queryAll", "list"].iter().any(|p| c.name.starts_with(p))
        }
        Lang::CSharp => {
            let n = c.name.strip_suffix("Async").unwrap_or(c.name);
            c.recv.is_some_and(|r| repository(cx.t.name(r))) && ["GetMany", "GetAll", "FindAll", "List"].iter().any(|p| n.starts_with(p))
        }
        _ => false,
    }
}

/// Is `name` a class whose rows are in a database?
fn model(cx: &Cx, name: &str) -> bool {
    let last = name.rsplit([':', '\\']).next().unwrap_or(name);
    let mut c = last.chars();
    let class = c.next().is_some_and(|c| c.is_uppercase()) && last.chars().any(|c| c.is_lowercase());
    class && match cx.project.filter(|p| !p.extends.is_empty() && !cx.js()) {
        Some(p) => p.is_model(last),
        // Alone, a file does not say where its classes come from.
        None => !matches!(last, "Dir" | "File" | "Set" | "Hash" | "Array" | "String" | "Object" | "Math" | "Promise" | "Time" | "Date" | "Process" | "Struct" | "Module" | "Class" | "Find" | "Gem" | "Bundler" | "Pathname"
            | "Rails" | "Regex" | "Reflect" | "Number" | "Symbol" | "List" | "Enumerable" | "Path" | "Directory" | "Arr" | "Str" | "Collection" | "Route" | "Config" | "Cache" | "Session" | "Schema" | "Validator" | "Finder" | "Assert" | "Registry"),
    }
}

/// The text of a statement in SQL, given as such or through a variable.
pub fn sql(cx: &Cx, id: NodeId) -> Option<String> {
    sql_through(cx, id, 0)
}

/// `depth` ends the walk where a name is made of itself: `q = q.format(x)`.
fn sql_through(cx: &Cx, id: NodeId, depth: u32) -> Option<String> {
    if depth > 16 {
        return None;
    }
    let next = |id| sql_through(cx, id, depth);
    let id = cx.bare(id);
    let text = match cx.kind(id) {
        Kind::Literal if cx.t.node(id).op == Op::Str => cx.text(id).to_owned(),
        Kind::Template => cx.text(id).to_owned(),
        Kind::Binary => return cx.t.child(id, Role::Left).and_then(next),
        Kind::Call => {
            // `text("SELECT …")`, `"…".format(…)`
            let c = cx.called(id)?;
            return c.args.first().copied().filter(|_| c.name == "text" || c.name == "Sprintf").or(c.recv.filter(|_| c.name == "format")).and_then(next);
        }
        Kind::Name => {
            let defs = cx.defs(id);
            let [d] = defs[..] else { return None };
            return d.value.filter(|_| d.how == How::Set).filter(|v| !matches!(cx.kind(*v), Kind::Name)).and_then(|v| sql_through(cx, v, depth + 1));
        }
        _ => return None,
    };
    let body = text.trim_start_matches(|c: char| "rfbuRFBU@$'\"`#".contains(c) || c.is_whitespace());
    let verb: String = body.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase();
    let more = body[verb.len()..].starts_with(char::is_whitespace);
    (more && matches!(verb.as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "WITH" | "REPLACE") && body.contains(' ')).then(|| body.trim_end_matches(['"', '\'', '`']).to_owned())
}

/// A PHP builder chain whose end sends one query: `->fetchRow()`, `DB::table(…)->get()`.
/// A collection in memory has no builder at its start, and is left alone.
fn php_builder(cx: &Cx, id: NodeId, c: &crate::facts::Called) -> Option<Query> {
    if cx.t.lang != Lang::Php {
        return None;
    }
    let bare: Vec<String> = chain(cx, id)
        .iter()
        .map(|n| n.trim_start_matches('$').rsplit(['\\', ':', '.']).next().unwrap_or(n).to_owned())
        .collect();
    let starts = ["newSelectQueryBuilder", "newInsertQueryBuilder", "newUpdateQueryBuilder", "newDeleteQueryBuilder"];
    let doctrine = bare.iter().position(|n| starts.contains(&n.as_str()));
    let distinctive = matches!(c.name, "fetchRow" | "fetchResultSet" | "fetchField" | "fetchFieldValues" | "fetchRowCount");
    let laravel = bare.windows(2).any(|w| w[1] == "table")
        || bare.first().is_some_and(|n| n.chars().next().is_some_and(char::is_uppercase)) && matches!(bare.get(1).map(String::as_str), Some("query" | "where"));
    let execute = doctrine.is_some()
        || laravel
        || c.recv.is_some_and(|r| cx.kind(cx.bare(r)) == Kind::Call)
        || bare[..bare.len().saturating_sub(1)].iter().any(|n| matches!(n.as_str(), "select" | "from" | "where" | "table" | "query"));
    let (one, write) = match c.name {
        "fetchRow" | "fetchField" | "fetchRowCount" if doctrine.is_some() || distinctive => (true, false),
        "fetchResultSet" | "fetchFieldValues" if doctrine.is_some() || distinctive => (false, false),
        "execute" if execute => {
            let write = doctrine.is_some_and(|p| ["Insert", "Update", "Delete"].iter().any(|w| bare[p].contains(w)));
            (true, write)
        }
        "get" if laravel || doctrine.is_some() => (false, false),
        "first" | "find" | "exists" | "count" | "value" if laravel || doctrine.is_some() => (true, false),
        "insert" | "update" | "delete" if laravel || doctrine.is_some() => (true, true),
        _ => return None,
    };
    Some(Query { via: Via::Builder, one, write })
}

/// `DB::select('… where id = ?', [$id])` and its kin: one query each time.
fn php_facade(cx: &Cx, c: &crate::facts::Called) -> Option<Query> {
    if cx.t.lang != Lang::Php || !matches!(c.name, "select" | "insert" | "update" | "delete" | "statement") {
        return None;
    }
    let r = c.recv?;
    let name = cx.t.name(r).rsplit('\\').next().unwrap_or("");
    if name != "DB" {
        return None;
    }
    let text = statement(cx, c)?;
    let upper = text.to_ascii_uppercase();
    let write = !upper.starts_with("SELECT") && !upper.starts_with("WITH");
    Some(Query { via: Via::Sql, one: write, write })
}

pub fn query(cx: &Cx, id: NodeId) -> Option<Query> {
    let c = cx.called(id)?;
    let t = cx.t;
    let full = cx.full(id).unwrap_or_default();
    let q = |via, one, write| Some(Query { via, one, write });
    // SQL written out, whatever runs it.
    let runs = matches!(
        c.name,
        "execute" | "query" | "Query" | "QueryRow" | "QueryContext" | "QueryRowContext" | "Exec" | "ExecContext" | "exec" | "query_row" | "get_row" | "get_var" | "get_results" | "get_col" | "QueryAsync" | "ExecuteAsync"
            | "QueryFirstOrDefault" | "QueryFirstOrDefaultAsync" | "QuerySingle" | "QuerySingleAsync" | "Execute" | "fetch_one" | "fetchone" | "fetchrow" | "fetchval" | "raw" | "$queryRaw" | "all" | "get" | "run" | "mysqli_query" | "exec_query" | "Select" | "Get"
            | "executeQuery" | "executeUpdate" | "queryForObject" | "queryForList" | "queryForMap" | "rawQuery" | "execSQL" | "update"
    ) || c.name == "first" && prepared(cx, &c).is_some();
    if runs {
        if let Some(text) = statement(cx, &c) {
            let upper = text.to_ascii_uppercase();
            let write = !upper.starts_with("SELECT") && !upper.starts_with("WITH");
            let one = write || matches!(c.name, "QueryRow" | "QueryRowContext" | "query_row" | "get_row" | "get_var" | "fetchone" | "fetchrow" | "fetchval" | "QueryFirstOrDefault" | "QueryFirstOrDefaultAsync" | "get" | "Get" | "first" | "queryForObject" | "queryForMap") || upper.trim_end_matches(';').trim_end().ends_with("LIMIT 1");
            return q(Via::Sql, one, write);
        }
    }
    let root = full.split('.').next().unwrap_or("");
    if matches!(t.lang, Lang::TypeScript | Lang::JavaScript | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Go | Lang::Python | Lang::Php) && c.recv.is_some_and(|r| repository(cx.t.name(r))) {
        let l = c.name.to_ascii_lowercase().replace('_', "");
        let l = l.strip_suffix("async").unwrap_or(&l);
        let own = !matches!(cx.kind(c.recv?), Kind::Call);
        if own && !c.args.is_empty() && matches!(l, "findone" | "findoneby" | "findoneorfail" | "findonebyorfail" | "findbyid" | "getbyid" | "findunique" | "getone") {
            return q(Via::Repository, true, false);
        }
    }
    match t.lang {
        Lang::Python => {
            let Some(r) = c.recv else { return None };
            let chain = chain(cx, r);
            if chain.iter().any(|x| x == "objects") {
                return match c.name {
                    "get" => q(Via::Django, true, false),
                    "first" | "last" | "exists" | "count" | "latest" => q(Via::Django, true, false),
                    "create" => q(Via::Django, true, true),
                    // Lazy: the last call of the chain asks.
                    "filter" | "all" | "exclude" if !longer(cx, id) && read_here(cx, id) => q(Via::Django, false, false),
                    _ => None,
                };
            }
            let session = chain.first().is_some_and(|f| f.ends_with("session")) || chain.get(1).is_some_and(|f| f == "session" || f == "db");
            if session {
                return match c.name {
                    "get" if c.args.len() == 2 => q(Via::SqlAlchemy, true, false),
                    "get" | "first" | "one" | "one_or_none" | "scalar" if chain.iter().any(|x| x == "query") => q(Via::SqlAlchemy, true, false),
                    "all" if chain.iter().any(|x| x == "query") => q(Via::SqlAlchemy, false, false),
                    _ => None,
                };
            }
            if matches!(root, "requests" | "httpx") && matches!(c.name, "get" | "post" | "put" | "delete" | "patch" | "head") {
                return q(Via::Http, false, c.name != "get");
            }
            None
        }
        Lang::Ruby => {
            let r = c.recv?;
            let name = t.name(r);
            if !matches!(cx.kind(r), Kind::Name | Kind::Member) || !model(cx, name) {
                return None;
            }
            let block = c.args.iter().any(|a| cx.kind(*a) == Kind::Function);
            match c.name {
                "find" if c.args.len() == 1 && !block => q(Via::Rails, true, false),
                "find_by" | "find_by!" => q(Via::Rails, true, false),
                "where" => q(Via::Rails, false, false),
                _ => None,
            }
        }
        Lang::Php => {
            if let Some(q) = php_facade(cx, &c) {
                return Some(q);
            }
            if let Some(q) = php_builder(cx, id, &c) {
                return Some(q);
            }
            let r = c.recv?;
            let name = t.name(r).rsplit('\\').next().unwrap_or("");
            let direct = matches!(cx.kind(r), Kind::Name) && !cx.text(r).starts_with('$') && model(cx, name);
            match c.name {
                "find" | "findOrFail" if direct && c.args.len() == 1 => q(Via::Eloquent, true, false),
                "first" | "firstOrFail" | "get" | "exists" | "count" | "value" => {
                    let head = chain(cx, r);
                    let inner = cx.called(r)?;
                    let from = head.first().is_some_and(|h| model(cx, h)) && head.get(1).is_some_and(|w| w == "where" || w == "query");
                    (from && matches!(inner.name, "where" | "whereNull" | "whereNotNull" | "with" | "select")).then_some(Query { via: Via::Eloquent, one: c.name != "get", write: false })
                }
                _ => None,
            }
        }
        Lang::JavaScript | Lang::TypeScript => {
            if c.recv.is_none() {
                return if c.name == "fetch" && !crate::whole::work::bare_own(cx, id, &c) { q(Via::Http, false, c.args.len() > 1 && cx.text(c.args[1]).contains("method")) } else { None };
            }
            let parts: Vec<&str> = full.split('.').collect();
            let prisma = parts.iter().any(|p| matches!(p.to_ascii_lowercase().as_str(), "prisma" | "tx" | "db")) && parts.len() >= 3;
            if prisma && matches!(c.name, "findUnique" | "findFirst" | "findMany" | "create" | "update" | "delete" | "upsert" | "count" | "findUniqueOrThrow") {
                let write = matches!(c.name, "create" | "update" | "delete" | "upsert");
                return q(Via::Prisma, c.name != "findMany", write);
            }
            if parts.len() == 2 && model(cx, parts[0]) {
                match c.name {
                    "findById" => return q(Via::Mongoose, true, false),
                    "findByPk" => return q(Via::Sequelize, true, false),
                    "findOne" => return q(if cx.text(id).contains("where") { Via::Sequelize } else { Via::Mongoose }, true, false),
                    "findAll" => return q(Via::Sequelize, false, false),
                    _ => {}
                }
            }
            if root == "axios" && matches!(c.name, "get" | "post" | "put" | "delete" | "patch") && !crate::whole::work::method_own(cx, &c) {
                return q(Via::Http, false, c.name != "get");
            }
            None
        }
        Lang::Go => {
            let chain = chain(cx, c.recv?);
            let db = chain.iter().take(3).any(|x| matches!(x.as_str(), "db" | "DB" | "tx" | "gorm"));
            if db && matches!(c.name, "First" | "Take" | "Find" | "Last") && c.args.first().is_some_and(|a| t.node(*a).op == Op::Ref) {
                return q(Via::Gorm, c.name != "Find", false);
            }
            if db && c.name == "Create" && c.args.first().is_some_and(|a| t.node(*a).op == Op::Ref) {
                return q(Via::Gorm, true, true);
            }
            if root == "http" && matches!(c.name, "Get" | "Post") {
                return q(Via::Http, false, c.name == "Post");
            }
            None
        }
        Lang::Swift => {
            let receiver = cx.text(c.recv?);
            if receiver.ends_with("Context") || matches!(receiver, "context" | "db") {
                match c.name {
                    "fetch" | "count" => return q(Via::Sql, false, false),
                    "save" => return q(Via::Sql, false, true),
                    _ => {}
                }
            }
            if receiver.contains("URLSession") && matches!(c.name, "data" | "download" | "upload") {
                return q(Via::Http, false, c.name == "upload");
            }
            None
        }
        // `entityManager.find(User.class, id)`
        Lang::Java | Lang::Kotlin => {
            let on = crate::size::words(t.name(c.recv?));
            let session = matches!(on.last().map(String::as_str), Some("em" | "manager" | "session")) && on.first().is_some_and(|w| matches!(w.as_str(), "em" | "entity" | "session"));
            if session && c.args.len() == 2 && matches!(c.name, "find" | "get" | "getReference") && cx.text(c.args[0]).contains("class") {
                return q(Via::Repository, true, false);
            }
            None
        }
        Lang::CSharp => {
            let chain = chain(cx, c.recv?);
            let ef = chain.iter().take(2).any(|x| {
                let l = x.to_ascii_lowercase();
                l.ends_with("context") && l != "httpcontext" || matches!(l.trim_start_matches('_'), "db" | "dbcontext")
            }) && chain.len() >= 2;
            if ef {
                return match c.name {
                    "FirstOrDefaultAsync" | "FirstAsync" | "SingleOrDefaultAsync" | "SingleAsync" | "FirstOrDefault" | "First" | "Single" | "SingleOrDefault" | "AnyAsync" | "Any" => q(Via::Ef, true, false),
                    "Find" | "FindAsync" => q(Via::Ef, true, false),
                    "ToListAsync" | "ToList" => q(Via::Ef, false, false),
                    _ => None,
                };
            }
            None
        }
        _ => None,
    }
}

/// `a.b(…).c(…)` as `a`, `b`, `c`: the first names first.
pub fn chain(cx: &Cx, id: NodeId) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = cx.bare(id);
    for _ in 0..12 {
        match cx.kind(at) {
            Kind::Name => {
                out.push(cx.t.name(at).to_owned());
                break;
            }
            Kind::This => {
                out.push("this".into());
                break;
            }
            Kind::Member => {
                out.push(cx.t.name(at).to_owned());
                let Some(o) = cx.t.child(at, Role::Object) else { break };
                at = cx.bare(o);
            }
            Kind::Call => {
                let Some(c) = cx.t.child(at, Role::Callee) else { break };
                at = c;
            }
            _ => break,
        }
    }
    out.reverse();
    if matches!(out.first().map(String::as_str), Some("this" | "self")) && out.len() > 1 {
        out.remove(0);
    }
    out
}

/// The SQL a call runs: its own, or that of the statement prepared before.
pub fn statement(cx: &Cx, c: &crate::facts::Called) -> Option<String> {
    if let Some(s) = c.args.iter().take(2).find_map(|a| sql(cx, *a)) {
        return Some(s);
    }
    if let Some((made, _)) = prepared(cx, c) {
        return made.args.iter().take(2).find_map(|a| sql(cx, *a));
    }
    let r = c.recv?;
    let defs = cx.defs(r);
    let [d] = defs[..] else { return None };
    let made = cx.called(d.value?).filter(|m| matches!(m.name, "prepare" | "Prepare" | "PrepareContext"))?;
    made.args.iter().take(2).find_map(|a| sql(cx, *a))
}

/// `db.prepare("…").bind(id).first()`, all in one: what prepares, and what is bound.
fn prepared<'a>(cx: &'a Cx, c: &crate::facts::Called<'a>) -> Option<(crate::facts::Called<'a>, Vec<NodeId>)> {
    let mut on = cx.called(cx.bare(c.recv?))?;
    let mut given = Vec::new();
    if on.name == "bind" {
        given = on.args.clone();
        on = cx.called(cx.bare(on.recv?))?;
    }
    (on.name == "prepare").then_some((on, given))
}

/// Are the rows read, or is it a query given to another one?
fn read_here(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    let up = cx.up[id as usize];
    if cx.text(id).contains("OuterRef") {
        return false;
    }
    match cx.kind(up) {
        _ if t.node(id).role == Role::Iter => true,
        Kind::Assign | Kind::Let | Kind::Spread | Kind::Index => true,
        Kind::If | Kind::Loop => t.node(id).role == Role::Cond,
        Kind::Call => cx.called(up).is_some_and(|c| c.recv.is_none() && matches!(c.name, "list" | "set" | "len" | "sorted" | "tuple" | "dict" | "bool" | "enumerate" | "zip" | "sum" | "any" | "all" | "max" | "min")),
        _ => false,
    }
}

/// Is `id` the receiver of a call that goes on with the same query?
fn longer(cx: &Cx, id: NodeId) -> bool {
    let p = cx.up[id as usize];
    cx.kind(p) == Kind::Member && matches!(cx.t.name(p), "filter" | "exclude" | "order_by" | "first" | "last" | "exists" | "count" | "latest" | "values" | "values_list" | "all" | "select_related" | "prefetch_related" | "distinct" | "update" | "delete" | "aggregate" | "annotate" | "get")
}

const COMPARED: &[&str] = &["lt", "lte", "gt", "gte", "contains", "icontains", "in", "isnull", "startswith", "istartswith", "endswith", "range", "date", "ne", "regex", "iexact", "year", "month", "day", "overlap"];

/// The equalities of a query, wherever its library writes them. `None` when
/// something else than equalities may choose the rows.
pub fn conditions(cx: &Cx, id: NodeId, q: &Query) -> Option<Vec<Condition>> {
    let t = cx.t;
    let mut out = Vec::new();
    let c = cx.called(id)?;
    let one = |field: &str, value: NodeId, whole: NodeId| Condition { field: field.to_owned(), value: cx.bare(value), text: cx.text(whole).to_owned() };
    let entries = |map: NodeId, out: &mut Vec<Condition>| {
        for e in t.children(map).filter(|e| cx.kind(*e) == Kind::Entry) {
            let field = t.child(e, Role::Key).map_or(t.name(e), |k| t.name(k));
            if let Some(v) = t.child(e, Role::Value) {
                out.push(one(field.trim_matches(['"', '\'', ':']), v, e));
            }
        }
    };
    match q.via {
        Via::Sql => {
            let at = c.args.iter().position(|a| sql(cx, *a).is_some());
            let bound = prepared(cx, &c).map(|p| p.1).unwrap_or_default();
            for a in c.args[at.map_or(0, |a| a + 1)..].iter().chain(&bound) {
                if cx.kind(*a) == Kind::Map {
                    entries(*a, &mut out);
                } else if matches!(cx.kind(*a), Kind::List | Kind::Tuple) {
                    out.extend(t.children(*a).map(|v| one("?", v, v)));
                } else {
                    out.push(one("?", *a, *a));
                }
            }
            // `f"… WHERE id = {x}"`
            if let (true, Some(at)) = (out.is_empty(), at) {
                out.extend(t.subtree(c.args[at]).filter(|n| t.node(*n).role == Role::Part && cx.kind(*n) != Kind::Literal).map(|v| one("?", v, v)));
            }
        }
        Via::Django | Via::SqlAlchemy | Via::Rails | Via::Eloquent | Via::Builder | Via::Gorm => {
            let mut at = id;
            while let Some(c) = cx.called(at) {
                let before = out.len();
                if matches!(c.name, "exclude" | "not" | "whereNot" | "whereNotIn" | "or" | "orWhere" | "Or" | "Not") {
                    return None;
                }
                let chooses = matches!(c.name, "get" | "filter" | "filter_by" | "where" | "Where" | "find" | "find_by" | "find_by!" | "findOrFail" | "First" | "Take" | "Find" | "Last");
                for a in c.args.iter().filter(|_| chooses) {
                    match cx.kind(*a) {
                        Kind::NamedArg => out.push(one(t.name(*a), t.child(*a, Role::Value)?, *a)),
                        Kind::Entry => {
                            let field = t.child(*a, Role::Key).map_or(t.name(*a), |k| t.name(k));
                            out.push(one(field.trim_matches(['"', '\'', ':']), t.child(*a, Role::Value)?, *a));
                        }
                        Kind::Map => entries(*a, &mut out),
                        Kind::Binary if t.node(*a).op == Op::Eq => {
                            let l = t.child(*a, Role::Left)?;
                            out.push(one(cx.text(l), t.child(*a, Role::Right)?, *a));
                        }
                        _ => {}
                    }
                }
                let plain = matches!(c.name, "find" | "findOrFail") && c.args.len() == 1 || c.name == "get" && q.via == Via::SqlAlchemy;
                let written = c.args.first().is_some_and(|a| cx.kind(*a) == Kind::Literal);
                match (q.via, c.name) {
                    _ if plain && out.is_empty() => out.push(one("id", *c.args.last()?, *c.args.last()?)),
                    (Via::Eloquent | Via::Builder, "where") if c.args.len() == 2 && written => {
                        let field = t.name(c.args[0]).trim_matches(['"', '\'']).to_owned();
                        out.push(one(&field, c.args[1], c.args[1]));
                    }
                    (Via::Gorm, "Where") if c.args.len() == 2 && written => {
                        let s = t.name(c.args[0]).trim_matches(['"', '`']).to_owned();
                        let field = s.split('=').next().unwrap_or("").trim().to_owned();
                        (s.matches('?').count() == 1 && s.contains('=') && !s.contains(['<', '>'])).then_some(())?;
                        out.push(one(&field, c.args[1], c.args[1]));
                    }
                    (Via::Gorm, "First" | "Take" | "Find" | "Last") if c.args.len() == 2 => out.push(one("id", c.args[1], c.args[1])),
                    // A condition in words, or of several parts.
                    (_, "where" | "filter" | "Where" | "exclude" | "whereRaw" | "not") if !c.args.is_empty() && out.len() == before => return None,
                    _ => {}
                }
                match c.recv {
                    Some(r) => at = cx.bare(r),
                    None => break,
                }
            }
        }
        Via::Repository => {
            // Keys come last, after a context.
            let last = *c.args.iter().rfind(|a| !matches!(cx.text(**a), "ct" | "token" | "cancellationToken"))?;
            if cx.kind(last) != Kind::Map {
                out.push(one("id", last, last));
            } else {
                let w = t.children(last).find(|e| t.name(*e) == "where").and_then(|e| t.child(e, Role::Value)).unwrap_or(last);
                (cx.kind(w) == Kind::Map && !t.children(w).any(|e| cx.kind(e) == Kind::Spread)).then_some(())?;
                entries(w, &mut out);
            }
        }
        Via::Prisma | Via::Sequelize | Via::Mongoose => {
            let first = *c.args.first()?;
            if cx.kind(first) != Kind::Map {
                out.push(one(if q.via == Via::Mongoose { "_id" } else { "id" }, first, first));
            } else if q.via == Via::Mongoose {
                entries(first, &mut out);
            } else {
                let w = t.children(first).find(|e| t.name(*e) == "where").and_then(|e| t.child(e, Role::Value))?;
                (cx.kind(w) == Kind::Map).then_some(())?;
                (!t.children(w).any(|e| cx.kind(e) == Kind::Spread)).then_some(())?;
                entries(w, &mut out);
            }
        }
        Via::Ef => {
            let a = *c.args.first()?;
            if cx.kind(a) != Kind::Function {
                out.push(one("row.Id", a, a));
            } else {
                let p = t.name(t.child(a, Role::Param)?);
                let body = t.children(t.child(a, Role::Body)?).next()?;
                let mut todo = vec![if cx.kind(body) == Kind::Return { t.child(body, Role::Value)? } else { body }];
                while let Some(n) = todo.pop() {
                    let (l, r) = (t.child(n, Role::Left)?, t.child(n, Role::Right)?);
                    match t.node(n).op {
                        Op::And => todo.extend([l, r]),
                        Op::Eq => {
                            let on = |x: NodeId| cx.names_in(x).iter().any(|y| y.split('.').next() == Some(p));
                            let (l, r) = if on(l) { (l, r) } else { (r, l) };
                            out.push(one(cx.text(l), r, n));
                        }
                        _ => return None,
                    }
                }
            }
        }
        Via::Http => return None,
    }
    Some(out)
}

/// The one condition that changes with the element, and the others.
pub fn chosen(cx: &Cx, id: NodeId, q: &Query, varies: &dyn Fn(NodeId) -> bool) -> Option<(Condition, Vec<String>)> {
    let all = conditions(cx, id, q)?;
    let (mut keys, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|c| varies(c.value));
    let key = keys.pop().filter(|_| keys.is_empty())?;
    // `where(id: status_ids)` asks for many already.
    let last = crate::size::words(cx.t.name(key.value)).pop().unwrap_or_default();
    let several = cx.t.subtree(key.value).any(|n| cx.kind(n) == Kind::Function || cx.called(n).is_some_and(|c| matches!(c.name, "map" | "filter_map" | "flat_map" | "pluck" | "select" | "Select" | "values_list" | "keys" | "modelKeys")));
    if several || matches!(last.as_str(), "ids" | "keys" | "pks" | "uris" | "uuids" | "list") {
        return None;
    }
    let compared = key.field.rsplit("__").next().is_some_and(|l| COMPARED.contains(&l)) && key.field.contains("__");
    let simple = !matches!(cx.kind(key.value), Kind::Map | Kind::List | Kind::Range | Kind::Function | Kind::Binary);
    (simple && !compared).then(|| (key, rest.into_iter().map(|c| c.text).collect()))
}
