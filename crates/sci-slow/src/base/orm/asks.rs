//! Calls to a library that reads tables, as the statements they stand for.
use super::super::sql::{Cmp, Cond, Statement, Verb};
use super::{against, col, last_name, list, made, named, steps, test, word, Asked, Step};
use crate::facts::{Cx, How};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};

pub fn asks(cx: &Cx) -> Vec<(Statement, NodeId)> {
    let t = cx.t;
    let mut out = Vec::new();
    let mut inside = 0;
    for id in 0..t.nodes.len() as NodeId {
        // The whole chain, once.
        let top = matches!(cx.kind(id), Kind::Call | Kind::Index) && id >= inside && {
            let up = cx.up[id as usize];
            up == NONE || !(cx.kind(up) == Kind::Member || cx.kind(up) == Kind::Index && t.node(id).role == Role::Object)
        };
        if !top {
            continue;
        }
        let s = steps(cx, id);
        let asked = match t.lang {
            Lang::Python => python(cx, &s, id),
            Lang::TypeScript | Lang::JavaScript => script(cx, &s, id),
            Lang::Ruby => ruby(cx, &s),
            Lang::Php => php(cx, &s),
            Lang::CSharp => csharp(cx, &s),
            Lang::Go => go(cx, &s, id),
            _ => None,
        };
        if let Some(a) = asked {
            // What is written in its arguments is a part of it.
            inside = if a.verb == Verb::Select { t.subtree(id).end } else { id + 1 };
            out.push((a.done(), id));
        }
    }
    out
}

fn class_name(n: &str) -> bool {
    let n = n.rsplit(['\\', ':', '.']).next().unwrap_or(n);
    n.chars().next().is_some_and(char::is_uppercase) && n.chars().any(char::is_lowercase)
}

fn bare(n: &str) -> &str {
    n.rsplit(['\\', ':', '.']).next().unwrap_or(n)
}

// ---- Python -------------------------------------------------------------------

fn python(cx: &Cx, s: &[Step], id: NodeId) -> Option<Asked> {
    let at = s.iter().position(|x| x.name == "objects");
    if let Some(i) = at.filter(|i| *i > 0 && class_name(s[i - 1].name)) {
        return django(cx, s[i - 1].name, &s[i + 1..]);
    }
    if let Some(i) = s.iter().position(|x| matches!(x.name, "query" | "select") && !x.args.is_empty()) {
        // `func.count(User.id)`, `User`, `User.id`
        let model = s[i].args.iter().find_map(|a| cx.t.subtree(*a).find(|n| cx.kind(*n) == Kind::Name && class_name(cx.t.name(*n))).map(|n| cx.t.name(n).to_owned()))?;
        return alchemy(cx, &model, &s[i..]);
    }
    if let Some(i) = s.iter().position(|x| x.name == "query" && x.args.is_empty()).filter(|i| *i > 0 && class_name(s[i - 1].name)) {
        return alchemy(cx, s[i - 1].name, &s[i..]);
    }
    // `session.add(Order(…))`
    if s.last().is_some_and(|x| matches!(x.name, "add" | "add_all" | "merge")) {
        let new = cx.t.subtree(id).skip(1).find_map(|n| cx.called(n).filter(|c| c.recv.is_none() && class_name(c.name)).map(|c| c.name.to_owned())).or_else(|| {
            let a = s.last()?.args.first()?;
            cx.defs(*a).into_iter().filter(|d| d.how == How::Set).find_map(|d| cx.called(cx.bare(d.value?)).filter(|c| class_name(c.name)).map(|c| c.name.to_owned()))
        })?;
        return Some(Asked { verb: Verb::Insert, ..Asked::of(&new) });
    }
    None
}

fn django(cx: &Cx, model: &str, s: &[Step]) -> Option<Asked> {
    let mut a = Asked::of(model);
    for x in s {
        match x.name {
            "filter" | "get" | "get_or_create" | "update_or_create" | "aget" | "afirst" => {
                for (name, v) in named(cx, &x.args) {
                    if name != "defaults" {
                        a.block.cond.push(lookup(cx, &name, v));
                    }
                }
                a.block.open |= x.args.iter().any(|v| cx.kind(*v) != Kind::NamedArg);
                match x.name {
                    "get" | "aget" => a.first(),
                    "get_or_create" => {
                        a.first();
                        a.verb = Verb::Insert;
                    }
                    "update_or_create" => {
                        a.first();
                        a.verb = Verb::Upsert;
                    }
                    _ => {}
                }
            }
            "exclude" => a.block.cond.push(Cond::Other),
            "order_by" => {
                for f in x.args.iter().filter_map(|v| word(cx, *v)) {
                    a.order(f.trim_start_matches('-'), f.starts_with('-'));
                }
            }
            "first" | "last" | "exists" | "latest" | "earliest" | "aexists" => {
                if let (true, Some(f)) = (matches!(x.name, "latest" | "earliest"), x.args.first().and_then(|v| word(cx, *v))) {
                    a.order(&f, x.name == "latest");
                }
                a.first();
            }
            "[]" => a.some(),
            "count" | "aggregate" | "acount" => a.block.totals = true,
            "values" | "annotate" if s.iter().any(|y| y.name == "annotate") && s.iter().any(|y| y.name == "values") => a.block.group.push(col("?")),
            "create" | "bulk_create" | "acreate" | "abulk_create" => a.verb = Verb::Insert,
            "update" | "bulk_update" | "aupdate" => a.verb = Verb::Update,
            "delete" | "adelete" => a.verb = Verb::Delete,
            "raw" | "extra" => return None,
            "select_related" | "prefetch_related" | "only" | "defer" | "values" | "values_list" | "distinct" | "annotate" | "using" | "all" | "iterator" | "reverse" | "select_for_update" | "in_bulk" | "alias" | "order" => {}
            // What a manager of the project does is not known.
            _ => a.block.open = true,
        }
    }
    Some(a)
}

/// `created_at__gte=x`
fn lookup(cx: &Cx, name: &str, v: NodeId) -> Cond {
    let mut parts = name.split("__");
    let field = parts.next().unwrap_or(name);
    let field = if field == "pk" { "id" } else { field };
    let rest: Vec<&str> = parts.collect();
    match rest[..] {
        [] | ["exact"] => against(cx, field, Cmp::Eq, v),
        ["id" | "pk"] | ["id", "exact"] => test(field, Cmp::Eq),
        ["in"] => test(field, Cmp::In),
        ["gt" | "gte" | "lt" | "lte" | "range"] => test(field, Cmp::Range),
        ["isnull"] => test(field, if cx.text(v) == "True" { Cmp::Null } else { Cmp::Not }),
        ["startswith"] => test(field, Cmp::Prefix),
        ["contains" | "icontains" | "endswith" | "iendswith" | "istartswith" | "regex" | "iregex" | "search"] => test(field, Cmp::Within),
        ["iexact"] => made("upper", field, Cmp::Eq),
        ["date" | "year" | "month" | "day" | "hour", ..] => made("date", field, Cmp::Eq),
        // Through another table.
        _ => Cond::Other,
    }
}

fn alchemy(cx: &Cx, model: &str, s: &[Step]) -> Option<Asked> {
    let mut a = Asked::of(model);
    let whole = s.first()?.args.iter().map(|v| cx.text(*v)).collect::<String>();
    a.block.totals = whole.contains("count(") || whole.contains("sum(") || whole.contains("max(");
    for x in s {
        match x.name {
            "filter" | "where" => {
                for v in &x.args {
                    let c = expression(cx, *v, &|n| member_of(cx, n, model));
                    a.block.open |= c == Cond::Hole;
                    a.block.cond.push(c);
                }
            }
            "filter_by" => a.block.cond.extend(named(cx, &x.args).into_iter().map(|(n, v)| against(cx, &n, Cmp::Eq, v))),
            "get" if !x.args.is_empty() => {
                a.block.cond.push(test("id", Cmp::Eq));
                a.first();
            }
            "order_by" => {
                for v in &x.args {
                    let n = cx.t.subtree(*v).find_map(|n| member_of(cx, n, model));
                    if let Some(n) = n {
                        a.order(&n, cx.text(*v).contains("desc"));
                    }
                }
            }
            "limit" | "[]" => a.some(),
            "first" | "one" | "one_or_none" | "exists" | "scalar_one_or_none" => a.first(),
            "count" => a.block.totals = true,
            "group_by" => a.block.group.push(col("?")),
            "join" | "outerjoin" | "select_from" | "union" | "having" => a.block.open |= x.name != "outerjoin",
            "delete" => a.verb = Verb::Delete,
            "update" => a.verb = Verb::Update,
            _ => {}
        }
    }
    Some(a)
}

/// `Order.status`, whatever stands before the model.
fn member_of(cx: &Cx, n: NodeId, model: &str) -> Option<String> {
    let o = cx.t.child(n, Role::Object).filter(|_| cx.kind(n) == Kind::Member)?;
    (last_name(cx, o)? == model).then(|| cx.t.name(n).to_owned())
}

/// A test written in the language: `Order.a == x`, `o.A == x && o.B > y`,
/// `and(eq(t.a, x), gt(t.b, y))`. `field` names the column of a node.
fn expression(cx: &Cx, id: NodeId, field: &dyn Fn(NodeId) -> Option<String>) -> Cond {
    let t = cx.t;
    let id = cx.bare(id);
    let n = t.node(id);
    let side = |s: NodeId| -> Option<(String, &'static str)> {
        let s = cx.bare(s);
        if let Some(f) = field(s) {
            return Some((f, ""));
        }
        // `func.lower(User.email)`, `o.Email.ToLower()`, `o.CreatedAt.Date`
        let by = match cx.kind(s) {
            Kind::Call => cx.called(s).map_or("", |c| c.name),
            Kind::Member => t.name(s),
            _ => return None,
        };
        let by = match by {
            "lower" | "ToLower" | "ToLowerInvariant" => "lower",
            "upper" | "ToUpper" | "ToUpperInvariant" => "upper",
            "date" | "Date" | "Year" | "Month" | "extract" => "date",
            "HasValue" => return None,
            _ => return None,
        };
        t.subtree(s).find_map(field).map(|f| (f, by))
    };
    let of = |f: (String, &'static str), cmp| if f.1.is_empty() { test(&f.0, cmp) } else { made(f.1, &f.0, cmp) };
    match n.kind {
        Kind::Binary => {
            let (Some(l), Some(r)) = (t.child(id, Role::Left), t.child(id, Role::Right)) else { return Cond::Other };
            match n.op {
                Op::And | Op::BitAnd => return Cond::And(vec![expression(cx, l, field), expression(cx, r, field)]),
                Op::Or | Op::BitOr => return Cond::Or(vec![expression(cx, l, field), expression(cx, r, field)]),
                _ => {}
            }
            let cmp = match n.op {
                Op::Eq | Op::Is => Cmp::Eq,
                Op::Ne | Op::IsNot => Cmp::Not,
                Op::Lt | Op::Le | Op::Gt | Op::Ge => Cmp::Range,
                Op::In => Cmp::In,
                _ => return Cond::Other,
            };
            match (side(l), side(r)) {
                (Some(_), Some(_)) => Cond::Other,
                (Some(f), None) if f.1.is_empty() => against(cx, &f.0, cmp, r),
                (Some(f), None) | (None, Some(f)) => of(f, cmp),
                _ => Cond::Other,
            }
        }
        Kind::Call => {
            let Some(c) = cx.called(id) else { return Cond::Other };
            let first = c.args.first().copied();
            let many = |all: &[NodeId]| all.iter().map(|a| expression(cx, *a, field)).collect::<Vec<_>>();
            match c.name {
                "and" | "and_" | "And" => return Cond::And(many(&c.args)),
                "or" | "or_" | "Or" => return Cond::Or(many(&c.args)),
                "not" | "not_" => return Cond::Other,
                _ => {}
            }
            // `eq(users.email, x)`
            if let (None, Some(f)) = (c.recv, first.and_then(side)) {
                let cmp = match c.name {
                    "eq" => Cmp::Eq,
                    "inArray" => Cmp::In,
                    "gt" | "gte" | "lt" | "lte" | "between" => Cmp::Range,
                    "like" => Cmp::Like,
                    "ilike" => Cmp::Within,
                    "isNull" => Cmp::Null,
                    _ => Cmp::Not,
                };
                return of(f, cmp);
            }
            // `User.id.in_(ids)`, `ids.Contains(o.Id)`, `o.Name.Contains(x)`
            if let Some(f) = c.recv.and_then(side) {
                let cmp = match c.name {
                    "in_" => Cmp::In,
                    "is_" => if first.is_some_and(|a| cx.text(a) == "None") { Cmp::Null } else { Cmp::Eq },
                    "between" => Cmp::Range,
                    "startswith" | "StartsWith" => Cmp::Prefix,
                    "like" => Cmp::Like,
                    "Equals" => Cmp::Eq,
                    "is_not" | "isnot" | "notin_" | "not_in" => Cmp::Not,
                    "contains" | "Contains" | "ilike" | "endswith" | "EndsWith" => Cmp::Within,
                    _ => return Cond::Other,
                };
                return of(f, cmp);
            }
            match (c.name, first.and_then(side)) {
                ("Contains", Some(f)) => of(f, Cmp::In),
                _ => Cond::Other,
            }
        }
        Kind::Unary if n.op == Op::Not => t.child(id, Role::Value).and_then(side).map_or(Cond::Other, |f| of(f, Cmp::Eq)),
        // `*filters`, `conditions`: made elsewhere.
        Kind::Spread | Kind::Name => Cond::Hole,
        _ => side(id).map_or(Cond::Other, |f| of(f, Cmp::Eq)),
    }
}

// ---- JavaScript ---------------------------------------------------------------

fn script(cx: &Cx, s: &[Step], id: NodeId) -> Option<Asked> {
    let t = cx.t;
    let last = s.last()?;
    let opts = |a: Option<&NodeId>| a.map(|a| named(cx, &[cx.bare(*a)])).unwrap_or_default();
    // `prisma.order.findMany({ where: … })`
    if let Some(i) = s.iter().position(|x| x.args.is_empty() && matches!(x.name, "prisma" | "db" | "tx" | "client" | "prismaClient" | "_prisma")) {
        if let [model, act, ..] = &s[i + 1..] {
            let verb = match act.name {
                "findMany" | "findFirst" | "findUnique" | "findUniqueOrThrow" | "findFirstOrThrow" | "count" | "aggregate" | "groupBy" => Some(Verb::Select),
                "create" | "createMany" | "createManyAndReturn" => Some(Verb::Insert),
                "upsert" => Some(Verb::Upsert),
                "update" | "updateMany" => Some(Verb::Update),
                "delete" | "deleteMany" => Some(Verb::Delete),
                _ => None,
            };
            if let Some(verb) = verb.filter(|_| model.args.is_empty() && model.name != "query") {
                let mut a = Asked { verb, ..Asked::of(model.name) };
                for (key, v) in opts(act.args.first()) {
                    match key.as_str() {
                        "where" if verb != Verb::Insert => {
                            let c = object(cx, v);
                            a.block.open |= c.contains(&Cond::Hole);
                            a.block.cond = c;
                        }
                        "orderBy" => {
                            for (f, d) in t.subtree(v).filter(|n| matches!(cx.kind(*n), Kind::Map)).flat_map(|m| named(cx, &[m])) {
                                if !matches!(cx.kind(cx.bare(d)), Kind::Map) {
                                    a.order(&f, cx.text(d).contains("desc"));
                                }
                            }
                        }
                        "take" | "first" => a.some(),
                        "by" => a.block.group.push(col("?")),
                        _ => {}
                    }
                }
                if matches!(act.name, "findFirst" | "findUnique" | "findUniqueOrThrow" | "findFirstOrThrow") {
                    a.first();
                }
                a.block.totals = matches!(act.name, "count" | "aggregate");
                return Some(a);
            }
        }
    }
    // Drizzle: `db.query.users.findFirst({ where: eq(users.email, x) })`
    if let Some(i) = s.iter().position(|x| x.name == "query" && x.args.is_empty()).filter(|i| s.len() > i + 2 && matches!(s[i + 2].name, "findFirst" | "findMany")) {
        let mut a = Asked::of(s[i + 1].name);
        for (key, v) in opts(s[i + 2].args.first()) {
            match key.as_str() {
                "where" => {
                    // `(users, { eq }) => eq(users.email, x)`
                    let v = if cx.kind(v) == Kind::Function { t.child(v, Role::Body)? } else { v };
                    let c = expression(cx, v, &|n| any_member(cx, n));
                    a.block.open |= c == Cond::Hole;
                    a.block.cond.push(c);
                }
                "orderBy" => {
                    if let Some(f) = t.subtree(v).find_map(|n| any_member(cx, n)) {
                        a.order(&f, cx.text(v).contains("desc"));
                    }
                }
                "limit" => a.some(),
                _ => {}
            }
        }
        if s[i + 2].name == "findFirst" {
            a.first();
        }
        return Some(a);
    }
    if let Some(i) = s.iter().position(|x| matches!(x.name, "select" | "selectDistinct" | "insert" | "update" | "delete")).filter(|i| *i > 0) {
        let from = s[i..].iter().find(|x| if s[i].name.starts_with("select") { x.name == "from" } else { true }).and_then(|x| x.args.first()).and_then(|a| last_name(cx, *a));
        if let Some(table) = from {
            let mut a = Asked::of(&table);
            a.verb = match s[i].name {
                "insert" => if s.iter().any(|x| x.name == "onConflictDoUpdate") { Verb::Upsert } else { Verb::Insert },
                "update" => Verb::Update,
                "delete" => Verb::Delete,
                _ => Verb::Select,
            };
            a.block.totals = s[i].args.first().is_some_and(|x| cx.text(*x).contains("count(") || cx.text(*x).contains("sum("));
            for x in &s[i + 1..] {
                match (x.name, x.args.first()) {
                    ("where", Some(v)) => {
                        let c = expression(cx, *v, &|n| member_of(cx, n, &table));
                        a.block.open |= c == Cond::Hole;
                        a.block.cond.push(c);
                    }
                    ("orderBy", Some(v)) => {
                        if let Some(f) = t.subtree(*v).find_map(|n| member_of(cx, n, &table)) {
                            a.order(&f, cx.text(*v).contains("desc"));
                        }
                    }
                    ("limit", _) => a.some(),
                    ("groupBy", _) => a.block.group.push(col("?")),
                    ("innerJoin" | "leftJoin", _) => a.block.open = true,
                    _ => {}
                }
            }
            return Some(a);
        }
    }
    // Mongoose: `User.find({ email })`; TypeORM: `this.userRepository.findOne({ where })`
    let find = |n: &str| matches!(n, "find" | "findOne" | "findOneBy" | "findBy" | "findOneOrFail" | "countDocuments" | "count" | "countBy" | "exists" | "existsBy" | "findOneAndUpdate" | "findOneAndDelete" | "updateOne" | "updateMany" | "deleteOne" | "deleteMany" | "distinct" | "create" | "insertMany" | "save" | "insert" | "findAll" | "findAndCount");
    let i = s.iter().position(|x| find(x.name)).filter(|i| *i > 0)?;
    let (who, act) = (&s[i - 1], &s[i]);
    let w = crate::size::words(who.name);
    let repo = w.len() > 1 && matches!(w.last()?.as_str(), "repository" | "repo");
    let model = if repo { w[..w.len() - 1].concat() } else if class_name(who.name) && who.args.is_empty() || who.name.ends_with("Model") { who.name.trim_end_matches("Model").to_owned() } else { return None };
    let mut a = Asked::of(&model);
    let first = opts(act.args.first());
    let sql = first.iter().any(|k| matches!(k.0.as_str(), "where" | "order" | "take" | "relations" | "select"));
    a.verb = match act.name {
        "create" | "insertMany" | "save" | "insert" => Verb::Insert,
        "findOneAndUpdate" | "updateOne" | "updateMany" => Verb::Update,
        "deleteOne" | "deleteMany" | "findOneAndDelete" => Verb::Delete,
        _ => Verb::Select,
    };
    if a.verb != Verb::Insert {
        if sql {
            for (key, v) in first {
                match key.as_str() {
                    "where" => a.block.cond = object(cx, v),
                    "order" => for (f, d) in named(cx, &[cx.bare(v)]) {
                        a.order(&f, cx.text(d).to_ascii_lowercase().contains("desc"));
                    },
                    "take" | "limit" => a.some(),
                    _ => {}
                }
            }
        } else if let Some(v) = act.args.first() {
            a.block.cond = object(cx, *v);
        }
        a.block.open |= a.block.cond.contains(&Cond::Hole);
    }
    if act.name.contains("One") || act.name == "exists" {
        a.first();
    }
    a.block.totals = act.name.starts_with("count");
    for x in &s[i + 1..] {
        match (x.name, x.args.first()) {
            ("sort", Some(v)) => {
                for (f, d) in named(cx, &[cx.bare(*v)]) {
                    a.order(&f, cx.text(d).contains('-'));
                }
                if let Some(f) = word(cx, *v) {
                    a.order(f.trim_start_matches('-'), f.starts_with('-'));
                }
            }
            ("limit", _) => a.some(),
            _ => {}
        }
    }
    let _ = (last, id);
    Some(a)
}

fn any_member(cx: &Cx, n: NodeId) -> Option<String> {
    let o = cx.t.child(n, Role::Object).filter(|_| cx.kind(n) == Kind::Member)?;
    (cx.kind(o) == Kind::Name && cx.t.node(n).role != Role::Callee).then(|| cx.t.name(n).to_owned())
}

/// `{ email, age: { gt: 3 }, OR: [ … ] }`
fn object(cx: &Cx, id: NodeId) -> Vec<Cond> {
    let t = cx.t;
    let id = cx.bare(id);
    if cx.kind(id) == Kind::List {
        return vec![Cond::Or(t.children(id).map(|c| Cond::And(object(cx, c))).collect())];
    }
    if cx.kind(id) != Kind::Map {
        return vec![Cond::Hole];
    }
    let mut out = Vec::new();
    if t.children(id).any(|c| cx.kind(c) == Kind::Spread) {
        out.push(Cond::Hole);
    }
    for (key, v) in named(cx, &[id]) {
        let v = cx.bare(v);
        match key.as_str() {
            "OR" | "$or" => {
                out.push(Cond::Or(t.children(v).map(|c| Cond::And(object(cx, c))).collect()));
                continue;
            }
            "AND" | "$and" => {
                out.extend(t.children(v).flat_map(|c| object(cx, c)));
                continue;
            }
            "NOT" | "$nor" | "$expr" | "$text" => {
                out.push(Cond::Other);
                continue;
            }
            _ => {}
        }
        let inner = named(cx, &[v]);
        let cmp = if cx.kind(v) == Kind::Map {
            let has = |l: &[&str]| inner.iter().any(|k| l.contains(&k.0.as_str()));
            if has(&["in", "$in"]) {
                Cmp::In
            } else if has(&["gt", "gte", "lt", "lte", "$gt", "$gte", "$lt", "$lte"]) {
                Cmp::Range
            } else if has(&["equals", "$eq"]) {
                Cmp::Eq
            } else if has(&["contains", "endsWith", "search", "$regex"]) {
                Cmp::Within
            } else if has(&["startsWith"]) {
                Cmp::Prefix
            } else if has(&["not", "notIn", "$ne", "$nin", "$exists"]) {
                Cmp::Not
            } else {
                // Another table, or a part of a document.
                out.push(Cond::Other);
                continue;
            }
        } else if let Some(c) = cx.called(v).filter(|c| c.recv.is_none()) {
            // TypeORM: `In(ids)`, `MoreThan(x)`
            match c.name {
                "In" => Cmp::In,
                "MoreThan" | "LessThan" | "MoreThanOrEqual" | "LessThanOrEqual" | "Between" => Cmp::Range,
                "Like" => Cmp::Like,
                "ILike" => Cmp::Within,
                "IsNull" => Cmp::Null,
                "Not" => Cmp::Not,
                _ => Cmp::Eq,
            }
        } else if t.node(v).op == Op::Null {
            Cmp::Null
        } else if t.node(v).op == Op::Regex {
            Cmp::Within
        } else {
            Cmp::Eq
        };
        out.push(against(cx, &key, cmp, v));
    }
    out
}

// ---- Ruby ---------------------------------------------------------------------

fn ruby(cx: &Cx, s: &[Step]) -> Option<Asked> {
    let model = s.first().filter(|m| class_name(m.name) && s.len() > 1)?;
    let known = |n: &str| n.starts_with("find_by") || matches!(n, "where" | "order" | "find" | "exists?" | "create" | "create!" | "insert_all" | "first" | "last" | "limit" | "all" | "pluck" | "count" | "find_or_create_by" | "find_or_create_by!" | "find_or_initialize_by" | "upsert" | "upsert_all" | "delete_all" | "update_all" | "destroy_all" | "sum" | "not" | "joins" | "includes" | "find_each" | "destroy_by" | "delete_by");
    if !known(s[1].name) {
        return None;
    }
    let mut a = Asked::of(bare(model.name));
    for x in &s[1..] {
        match x.name {
            "where" | "find_by" | "find_by!" | "exists?" | "find_or_create_by" | "find_or_create_by!" | "find_or_initialize_by" | "destroy_by" | "delete_by" | "rewhere" => {
                for (n, v) in named(cx, &x.args) {
                    a.block.cond.push(match cx.kind(cx.bare(v)) {
                        Kind::Map => Cond::Other,
                        Kind::List => test(&n, Cmp::In),
                        Kind::Range => test(&n, Cmp::Range),
                        _ if cx.text(v) == "nil" => test(&n, Cmp::Null),
                        _ => against(cx, &n, Cmp::Eq, v),
                    });
                }
                match x.args.first().map(|v| crate::whole::sql_text(cx, *v)) {
                    Some(Some(text)) if named(cx, &x.args[..1]).is_empty() => a.sql(&text),
                    Some(None) if x.name.starts_with("where") && named(cx, &x.args[..1]).is_empty() => a.block.open = true,
                    _ => {}
                }
                if x.name != "where" {
                    a.first();
                }
                if x.name.starts_with("find_or_create") {
                    a.verb = Verb::Insert;
                }
            }
            "find" if !x.args.is_empty() => {
                a.block.cond.push(test("id", Cmp::Eq));
                a.first();
            }
            "not" => a.block.cond.push(Cond::Other),
            "order" | "reorder" => {
                for (n, v) in named(cx, &x.args) {
                    a.order(&n, cx.text(v).contains("desc"));
                }
                for w in x.args.iter().filter_map(|v| word(cx, *v)) {
                    a.order(w.split_whitespace().next().unwrap_or(&w), w.to_ascii_lowercase().contains("desc"));
                }
            }
            "limit" | "take" => a.some(),
            "first" | "last" => {
                if a.block.order.is_empty() {
                    a.order("id", x.name == "last");
                }
                a.first();
            }
            "count" | "sum" | "maximum" | "minimum" | "average" => a.block.totals = true,
            "group" => a.block.group.push(col("?")),
            "joins" | "left_joins" | "merge" | "or" => a.block.open = true,
            "create" | "create!" | "insert_all" | "insert_all!" | "insert" => a.verb = Verb::Insert,
            "upsert" | "upsert_all" => a.verb = Verb::Upsert,
            "update_all" => a.verb = Verb::Update,
            "delete_all" | "destroy_all" => a.verb = Verb::Delete,
            n if n.starts_with("find_by_") => {
                a.block.cond.extend(n[8..].trim_end_matches('!').split("_and_").map(|c| test(c, Cmp::Eq)));
                a.first();
            }
            "includes" | "preload" | "eager_load" | "select" | "distinct" | "all" | "unscoped" | "readonly" | "lock" | "references" | "offset" | "async_load" | "load" => {}
            // Rows from here on, no more a query.
            "each" | "map" | "to_a" | "find_each" | "in_batches" | "find_in_batches" | "pluck" | "ids" | "size" | "length" | "any?" | "none?" | "empty?" | "present?" | "blank?" | "index_by" | "group_by" | "flat_map" | "to_h" | "each_with_object" | "pick" | "reject" | "filter_map" | "update" | "destroy" | "save" | "present" | "to_json" | "as_json" | "dup" | "sort_by" => break,
            // A scope of the project.
            _ => a.block.open = true,
        }
    }
    Some(a)
}

// ---- PHP ----------------------------------------------------------------------

fn php(cx: &Cx, s: &[Step]) -> Option<Asked> {
    let (table, from) = match s {
        [root, t, ..] if bare(root.name) == "DB" && t.name == "table" => (word(cx, *t.args.first()?)?.split_whitespace().next()?.to_owned(), 2),
        [root, x, ..] if class_name(root.name) && (x.name.starts_with("where") || matches!(x.name, "query" | "find" | "findOrFail" | "create" | "first" | "firstOrCreate" | "updateOrCreate" | "latest" | "orderBy" | "with" | "select" | "firstWhere" | "count" | "insert" | "upsert" | "orderByDesc" | "oldest" | "all")) => (bare(root.name).to_owned(), 1),
        _ => return None,
    };
    let mut a = Asked::of(&table);
    for x in &s[from..] {
        let name = x.args.first().and_then(|v| word(cx, *v)).map(|n| n.rsplit('.').next().unwrap_or(&n).to_owned());
        match x.name {
            "where" | "firstWhere" => {
                if x.name == "firstWhere" {
                    a.first();
                }
                let Some(n) = name else {
                    let pairs = named(cx, &x.args);
                    a.block.open |= pairs.is_empty();
                    a.block.cond.extend(pairs.into_iter().map(|(n, _)| test(&n, Cmp::Eq)));
                    continue;
                };
                let op = if x.args.len() > 2 { word(cx, x.args[1]).unwrap_or_default().to_ascii_lowercase() } else { "=".into() };
                a.block.cond.push(against(cx, &n, match op.as_str() {
                    "=" | "==" => Cmp::Eq,
                    "<" | "<=" | ">" | ">=" => Cmp::Range,
                    "like" => if crate::whole::sql_text(cx, x.args[2]).is_some_and(|t| t.starts_with('%')) { Cmp::Within } else { Cmp::Like },
                    _ => Cmp::Not,
                }, *x.args.last().unwrap_or(&0)));
            }
            "whereIn" => a.block.cond.extend(name.map(|n| test(&n, Cmp::In))),
            "whereNull" => a.block.cond.extend(name.map(|n| test(&n, Cmp::Null))),
            "whereBetween" => a.block.cond.extend(name.map(|n| test(&n, Cmp::Range))),
            "whereDate" | "whereYear" | "whereMonth" | "whereDay" => a.block.cond.extend(name.map(|n| made("date", &n, Cmp::Eq))),
            "whereNotNull" | "whereNotIn" | "whereColumn" => a.block.cond.push(Cond::Other),
            "whereRaw" => a.sql(&name.unwrap_or_default()),
            "orWhere" | "whereHas" | "when" | "whereDoesntHave" | "join" | "leftJoin" | "whereRelation" | "whereExists" | "scopes" => a.block.open = true,
            "find" | "findOrFail" => {
                a.block.cond.push(test("id", Cmp::Eq));
                a.first();
            }
            "orderBy" => a.block.order.extend(name.map(|n| (col(&n), x.args.get(1).is_some_and(|d| cx.text(*d).contains("desc"))))),
            "orderByDesc" => a.block.order.extend(name.map(|n| (col(&n), true))),
            "latest" | "oldest" => a.order(name.as_deref().unwrap_or("created_at"), x.name == "latest"),
            "first" | "firstOrFail" | "exists" | "value" => a.first(),
            "limit" | "take" | "paginate" | "simplePaginate" | "cursorPaginate" => a.some(),
            "count" | "sum" | "max" | "min" | "avg" => a.block.totals = true,
            "groupBy" => a.block.group.push(col("?")),
            "firstOrCreate" | "updateOrCreate" | "firstOrNew" => {
                a.block.cond.extend(named(cx, &x.args[..1.min(x.args.len())]).into_iter().map(|(n, _)| test(&n, Cmp::Eq)));
                a.first();
                a.verb = if x.name == "updateOrCreate" { Verb::Upsert } else { Verb::Insert };
            }
            "create" | "insert" | "insertGetId" | "insertOrIgnore" => a.verb = Verb::Insert,
            "upsert" => a.verb = Verb::Upsert,
            "update" | "increment" | "decrement" => a.verb = Verb::Update,
            "delete" | "forceDelete" => a.verb = Verb::Delete,
            "query" | "with" | "select" | "distinct" | "withCount" | "without" | "withoutEagerLoads" | "lockForUpdate" | "skip" | "offset" | "newQuery" | "withTrashed" => {}
            "get" | "all" | "pluck" | "each" | "chunk" | "chunkById" | "lazy" | "cursor" | "toArray" | "map" | "keyBy" | "eachById" | "lazyById" | "load" | "save" => break,
            // A scope of the project, or `whereEmail($x)`.
            _ => a.block.open = true,
        }
    }
    Some(a)
}

// ---- C# -----------------------------------------------------------------------

fn csharp(cx: &Cx, s: &[Step]) -> Option<Asked> {
    let t = cx.t;
    let context = |n: &str| {
        let l = n.trim_start_matches('_').to_ascii_lowercase();
        l == "db" || l == "ctx" || l.ends_with("context")
    };
    let i = s.iter().position(|x| x.args.is_empty() && context(x.name))?;
    let table = s.get(i + 1).filter(|x| x.args.is_empty() && class_name(x.name))?;
    let mut a = Asked::of(table.name);
    let test_of = |a: &mut Asked, f: NodeId| {
        let f = cx.bare(f);
        if cx.kind(f) != Kind::Function {
            a.block.open |= cx.kind(f) == Kind::Name;
            return;
        }
        let (Some(p), Some(b)) = (t.child(f, Role::Param).map(|p| t.name(p).to_owned()), t.child(f, Role::Body)) else { return };
        let c = expression(cx, b, &|n| {
            let o = t.child(n, Role::Object).filter(|_| cx.kind(n) == Kind::Member)?;
            (cx.kind(o) == Kind::Name && t.name(o) == p).then(|| t.name(n).to_owned())
        });
        match c {
            Cond::And(l) => flat(l, &mut a.block.cond),
            c => a.block.cond.push(c),
        }
    };
    for x in &s[i + 2..] {
        let n = x.name.strip_suffix("Async").unwrap_or(x.name);
        match n {
            "Where" | "FirstOrDefault" | "First" | "SingleOrDefault" | "Single" | "Any" | "Count" | "LongCount" | "LastOrDefault" => {
                if let Some(f) = x.args.first() {
                    test_of(&mut a, *f);
                }
                match n {
                    "Where" => {}
                    "Count" | "LongCount" => a.block.totals = true,
                    _ => a.first(),
                }
            }
            "Find" => {
                a.block.cond.push(test("Id", Cmp::Eq));
                a.first();
            }
            "OrderBy" | "OrderByDescending" => {
                if let Some(f) = x.args.first().and_then(|f| t.child(cx.bare(*f), Role::Body)).and_then(|b| any_member(cx, cx.bare(b))) {
                    a.order(&f, n == "OrderByDescending");
                }
            }
            "Take" => a.some(),
            "Sum" | "Max" | "Min" | "Average" => a.block.totals = true,
            "GroupBy" => a.block.group.push(col("?")),
            "Join" | "FromSqlRaw" | "FromSqlInterpolated" => a.block.open = true,
            "Add" | "AddRange" => a.verb = Verb::Insert,
            "Remove" | "RemoveRange" | "ExecuteDelete" => a.verb = Verb::Delete,
            "ExecuteUpdate" | "Update" => a.verb = Verb::Update,
            "ToList" | "ToArray" | "ToDictionary" | "AsEnumerable" | "ToHashSet" => break,
            "Include" | "ThenInclude" | "AsNoTracking" | "Select" | "Distinct" | "ThenBy" | "ThenByDescending" | "Skip" | "AsSplitQuery" | "AsQueryable" | "IgnoreQueryFilters" | "SaveChanges" => {}
            _ => a.block.open = true,
        }
    }
    Some(a)
}

fn flat(l: Vec<Cond>, out: &mut Vec<Cond>) {
    for c in l {
        match c {
            Cond::And(l) => flat(l, out),
            c => out.push(c),
        }
    }
}

// ---- Go -----------------------------------------------------------------------

fn go(cx: &Cx, s: &[Step], id: NodeId) -> Option<Asked> {
    let t = cx.t;
    let ends = s.iter().find(|x| matches!(x.name, "Find" | "First" | "Take" | "Last" | "Create" | "Save" | "Count" | "Delete" | "Update" | "Updates" | "Scan" | "Pluck" | "FirstOrCreate"))?;
    if !s.iter().any(|x| matches!(x.name.to_ascii_lowercase().as_str(), "db" | "tx" | "gorm" | "conn" | "database" | "orm")) {
        return None;
    }
    // The type of what is filled: `var orders []models.Order`, `&Order{}`.
    let type_of = |a: NodeId| -> Option<String> {
        let a = cx.bare(a);
        let text = match cx.kind(a) {
            Kind::Name => {
                let d = cx.defs(a).into_iter().next()?;
                match (d.ty, d.value) {
                    (Some(y), _) => cx.text(y).to_owned(),
                    (_, Some(v)) => cx.text(v).to_owned(),
                    _ if d.how == How::Param => cx.text(d.node).to_owned(),
                    _ => return None,
                }
            }
            _ => cx.text(a).to_owned(),
        };
        let text = text.strip_prefix("new(").or_else(|| text.strip_prefix("make(")).unwrap_or(&text);
        let head = text.split(['{', '(', ')', ',']).next().unwrap_or("").trim_start_matches(['&', '*', '[', ']', ' ']);
        let last = head.split_whitespace().last()?.trim_start_matches(['*', '[', ']']);
        Some(bare(last).to_owned()).filter(|n| class_name(n))
    };
    let model = s.iter().find(|x| x.name == "Model").and_then(|x| type_of(*x.args.first()?)).or_else(|| s.iter().find(|x| x.name == "Table").and_then(|x| word(cx, *x.args.first()?))).or_else(|| type_of(*ends.args.first()?))?;
    let mut a = Asked::of(&model);
    let cond = |a: &mut Asked, v: NodeId| match word(cx, v) {
        Some(text) if text.contains(['=', '>', '<']) || text.contains(' ') => a.sql(&text),
        _ => a.block.open = true,
    };
    for x in s {
        match x.name {
            "Where" => x.args.iter().take(1).for_each(|v| cond(&mut a, *v)),
            "Or" | "Joins" | "Scopes" => a.block.open = true,
            "Not" => a.block.cond.push(Cond::Other),
            "Order" => {
                if let Some(w) = x.args.first().and_then(|v| word(cx, *v)) {
                    a.order(w.split_whitespace().next().unwrap_or(&w), w.to_ascii_lowercase().contains("desc"));
                }
            }
            "Limit" => a.some(),
            "First" | "Take" | "Last" | "Find" => {
                match x.args.get(1) {
                    Some(v) if word(cx, *v).is_some() => cond(&mut a, *v),
                    Some(_) => a.block.cond.push(test("id", Cmp::Eq)),
                    None => {}
                }
                if x.name != "Find" {
                    a.first();
                }
            }
            "Count" => a.block.totals = true,
            "Group" => a.block.group.push(col("?")),
            "Create" => a.verb = Verb::Insert,
            "FirstOrCreate" => a.verb = Verb::Insert,
            "Save" => a.verb = Verb::Update,
            "Update" | "Updates" => a.verb = Verb::Update,
            "Delete" => a.verb = Verb::Delete,
            _ => {}
        }
    }
    let _ = (id, t, list(cx, id), flag::NEW);
    Some(a)
}
