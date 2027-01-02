//! Models and migrations, read as definitions of tables.
use super::super::sql::{Column, Define};
use super::super::plain;
use super::{entry, last_name, list, named, steps, truth, word, Maker};
use crate::facts::Cx;
use sci_uast::{Kind, Lang, NodeId, Op, Role};

type Out = Vec<(Define, NodeId)>;

pub fn defines(cx: &Cx, path: &str) -> Out {
    let t = cx.t;
    let mut out = Out::new();
    match t.lang {
        Lang::Python => classes(cx).for_each(|c| python(cx, c, &mut out)),
        Lang::Ruby => ruby(cx, path, &mut out),
        Lang::Php => laravel(cx, &mut out),
        Lang::CSharp => {
            classes(cx).for_each(|c| csharp(cx, c, &mut out));
            fluent(cx, &mut out);
        }
        Lang::Go => classes(cx).for_each(|c| gorm(cx, c, &mut out)),
        Lang::TypeScript | Lang::JavaScript => {
            classes(cx).for_each(|c| typeorm(cx, c, &mut out));
            script(cx, &mut out);
        }
        _ => {}
    }
    out
}

fn classes(cx: &Cx) -> std::vec::IntoIter<NodeId> {
    (0..cx.t.nodes.len() as NodeId).filter(|n| cx.kind(*n) == Kind::Class).collect::<Vec<_>>().into_iter()
}

/// The statements of the body of a class.
fn body(cx: &Cx, c: NodeId) -> std::vec::IntoIter<NodeId> {
    cx.t.with_role(c, Role::Body).flat_map(|b| if cx.kind(b) == Kind::Block { cx.t.children(b).collect::<Vec<_>>() } else { vec![b] }).collect::<Vec<_>>().into_iter()
}

fn table(name: &str, cols: Vec<Column>, keys: Vec<(Vec<String>, bool)>) -> Define {
    Define::Table { name: name.into(), cols, keys, foreign: Vec::new(), special: None, exists: false }
}

fn index(table: &str, on: Vec<String>, unique: bool) -> Option<Define> {
    (!on.is_empty()).then(|| Define::Index { name: String::new(), table: table.into(), on: on.into_iter().map(|c| plain(c.trim_start_matches('-'))).collect(), unique, partial: false, exists: false })
}

fn python(cx: &Cx, c: NodeId, out: &mut Out) {
    let t = cx.t;
    let name = t.name(c).to_owned();
    let bases: String = t.with_role(c, Role::Base).map(|b| cx.text(b).to_owned() + " ").collect();
    let mut cols: Vec<Column> = Vec::new();
    let (mut keys, mut more): (Vec<(Vec<String>, bool)>, Vec<(Vec<String>, bool)>) = Default::default();
    let mut said = None;
    let mut django = false;
    for s in body(cx, c) {
        if cx.kind(s) == Kind::Class && t.name(s) == "Meta" {
            for m in body(cx, s) {
                let (Some(target), Some(value)) = (t.child(m, Role::Target), t.child(m, Role::Value)) else { continue };
                match t.name(target) {
                    "db_table" => said = word(cx, value),
                    "unique_together" | "index_together" => {
                        let nested = t.children(value).any(|v| matches!(cx.kind(v), Kind::Tuple | Kind::List));
                        let groups: Vec<Vec<String>> = if nested { t.children(value).map(|v| list(cx, v)).collect() } else { vec![list(cx, value)] };
                        more.extend(groups.into_iter().map(|g| (g, t.name(target) == "unique_together")));
                    }
                    "indexes" | "constraints" => {
                        for i in t.children(value) {
                            let Some(call) = cx.called(i) else { continue };
                            let fields = named(cx, &call.args).into_iter().find(|a| a.0 == "fields").map(|a| list(cx, a.1)).unwrap_or_default();
                            // `Index("a", Lower("b"))`
                            let fields = if fields.is_empty() && call.name == "Index" { call.args.iter().filter_map(|a| word(cx, *a)).collect() } else { fields };
                            if !fields.is_empty() {
                                more.push((fields, call.name.contains("Unique")));
                            }
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }
        if !matches!(cx.kind(s), Kind::Let | Kind::Assign) {
            continue;
        }
        let Some(target) = t.child(s, Role::Target) else { continue };
        let field = t.name(target).to_owned();
        let Some(value) = t.child(s, Role::Value) else {
            // `name: str` of SQLModel.
            cols.push(Column { name: field, ty: t.child(s, Role::Type).map_or(String::new(), |y| t.name(y).to_ascii_lowercase()), ..Column::default() });
            continue;
        };
        if field == "__tablename__" {
            said = word(cx, value);
            continue;
        }
        if field == "__table_args__" {
            for i in t.subtree(value) {
                if let Some(call) = cx.called(i) {
                    let words: Vec<String> = call.args.iter().filter_map(|a| word(cx, *a).or_else(|| last_name(cx, *a))).collect();
                    match call.name {
                        "Index" => more.push((words.into_iter().skip(1).collect(), false)),
                        "UniqueConstraint" | "PrimaryKeyConstraint" => more.push((words, true)),
                        _ => {}
                    }
                }
            }
            continue;
        }
        let Some(call) = cx.called(cx.bare(value)) else { continue };
        let kw = named(cx, &call.args);
        let on = |k: &str| kw.iter().any(|a| a.0 == k && truth(cx, a.1));
        let off = |k: &str| kw.iter().any(|a| a.0 == k && cx.text(a.1) == "False");
        let mut one = Column { name: field.clone(), ty: call.name.to_ascii_lowercase(), primary: on("primary_key"), unique: on("unique"), indexed: on("db_index") || on("index"), refers: None, also: None };
        let field_of = call.recv.is_some_and(|r| cx.text(r).ends_with("models")) || call.name.ends_with("Field") || matches!(call.name, "ForeignKey" | "OneToOneField");
        if field_of && !matches!(call.name, "Column" | "mapped_column" | "Field") {
            django = true;
            match call.name {
                "ForeignKey" => {
                    one.indexed = !off("db_index");
                    one.refers = call.args.first().and_then(|a| word(cx, *a).or_else(|| last_name(cx, *a)));
                    one.name = field + "_id";
                }
                "OneToOneField" => {
                    one.unique = true;
                    one.name = field + "_id";
                }
                "SlugField" => one.indexed = !off("db_index"),
                "ManyToManyField" | "GenericForeignKey" | "GenericRelation" => continue,
                "DateTimeField" | "DateField" => one.ty = "timestamp".into(),
                "BooleanField" => one.ty = "boolean".into(),
                _ => {}
            }
        } else if matches!(call.name, "Column" | "mapped_column" | "Field") {
            let text = cx.text(value);
            one.ty = if text.contains("DateTime") || text.contains("TIMESTAMP") { "timestamp".into() } else if text.contains("Boolean") { "boolean".into() } else { t.child(s, Role::Type).map_or(String::new(), |y| t.name(y).to_ascii_lowercase().replace("mapped[", "").replace(']', "")) };
            // `Column("email", String)`
            if let Some(n) = call.args.first().and_then(|a| word(cx, *a)).filter(|n| !n.contains(['.', ' '])) {
                one.name = n;
            }
            one.refers = text.split_once("ForeignKey(").and_then(|x| x.1.split(['"', '\'']).nth(1)).and_then(|x| x.split('.').next()).map(str::to_owned).or_else(|| kw.iter().find(|a| a.0 == "foreign_key").and_then(|a| word(cx, a.1)).and_then(|x| x.split('.').next().map(str::to_owned)));
        } else {
            continue;
        }
        cols.push(one);
    }
    let alchemy = said.is_some() && !django || bases.contains("SQLModel") && t.with_role(c, Role::Base).count() > 0 && cx.text(c).contains("table=True") || bases.contains("db.Model");
    if !django && !alchemy || cols.is_empty() || django && !(bases.contains("Model") || bases.contains("Abstract") || bases.contains("Base") || bases.contains("Mixin")) {
        return;
    }
    if django && !cols.iter().any(|c| c.primary) {
        cols.insert(0, Column { name: "id".into(), ty: "integer".into(), primary: true, ..Column::default() });
    }
    let named_as = said.unwrap_or_else(|| name.clone());
    for (on, unique) in &mut more {
        for f in on.iter_mut() {
            *f = f.trim_start_matches('-').to_owned();
            if let Some(c) = cols.iter().find(|c| c.name == format!("{f}_id")) {
                *f = c.name.clone();
            }
        }
        if *unique {
            keys.push((std::mem::take(on), false));
        }
    }
    out.push((table(&named_as, cols, keys), c));
    out.extend(more.into_iter().filter(|m| !m.0.is_empty()).filter_map(|m| Some((index(&named_as, m.0, false)?, c))));
    out.push((Define::Model { model: name, table: named_as, maker: if django { Maker::Django } else { Maker::SqlAlchemy } }, c));
}

fn ruby(cx: &Cx, path: &str, out: &mut Out) {
    let t = cx.t;
    let unique = |args: &[NodeId]| named(cx, args).iter().any(|a| a.0 == "unique" && truth(cx, a.1));
    for id in 0..t.nodes.len() as NodeId {
        let Some(c) = cx.called(id) else { continue };
        match c.name {
            "create_table" | "change_table" => {
                let Some(name) = c.args.first().and_then(|a| word(cx, *a)) else { continue };
                let mut cols = vec![Column { name: "id".into(), ty: "integer".into(), primary: true, ..Column::default() }];
                let mut indexes = Vec::new();
                for n in t.subtree(id).skip(1) {
                    let Some(f) = cx.called(n).filter(|f| f.recv.is_some_and(|r| cx.kind(r) == Kind::Name)) else { continue };
                    let words: Vec<String> = f.args.iter().filter(|a| !matches!(cx.kind(**a), Kind::NamedArg | Kind::Entry | Kind::Map)).filter_map(|a| word(cx, *a)).collect();
                    let kw = named(cx, &f.args);
                    match f.name {
                        "index" => indexes.extend(f.args.first().and_then(|a| Some((index(&name, list(cx, *a), unique(&f.args))?, n)))),
                        "timestamps" => cols.extend(["created_at", "updated_at"].map(|c| Column { name: c.into(), ty: "timestamp".into(), ..Column::default() })),
                        "references" | "belongs_to" => {
                            let bare = kw.iter().any(|a| a.0 == "index" && cx.text(a.1) == "false");
                            let poly = kw.iter().any(|a| a.0 == "polymorphic" && truth(cx, a.1));
                            for w in words {
                                if poly {
                                    cols.push(Column { name: format!("{w}_type"), ty: "string".into(), ..Column::default() });
                                    indexes.extend(index(&name, vec![format!("{w}_type"), format!("{w}_id")], false).filter(|_| !bare).map(|i| (i, n)));
                                }
                                cols.push(Column { name: format!("{w}_id"), ty: "integer".into(), indexed: !bare && !poly, refers: Some(w), ..Column::default() });
                            }
                        }
                        "string" | "text" | "integer" | "bigint" | "datetime" | "timestamp" | "timestamptz" | "date" | "boolean" | "decimal" | "float" | "json" | "jsonb" | "uuid" | "binary" | "citext" | "inet" | "column" | "time" | "virtual" | "enum" | "tsvector" | "hstore" | "bigserial" => {
                            let indexed = kw.iter().any(|a| a.0 == "index" && cx.text(a.1) != "false");
                            let ty = if f.name == "datetime" { "timestamp" } else { f.name };
                            let names = if f.name == "column" { words.into_iter().take(1).collect() } else { words };
                            cols.extend(names.into_iter().map(|w| Column { name: w, ty: ty.into(), indexed, ..Column::default() }));
                        }
                        _ => {}
                    }
                }
                out.push((table(&name, cols, Vec::new()), id));
                out.extend(indexes);
                out.push((Define::Model { model: name.clone(), table: name, maker: Maker::Rails }, id));
            }
            "add_index" if c.args.len() > 1 => {
                if let Some(name) = word(cx, c.args[0]) {
                    out.extend(index(&name, list(cx, c.args[1]), unique(&c.args)).map(|i| (i, id)));
                }
            }
            "add_column" if c.args.len() > 2 => {
                if let (Some(name), Some(col), Some(ty)) = (word(cx, c.args[0]), word(cx, c.args[1]), word(cx, c.args[2])) {
                    out.push((Define::Column { table: name, col: Column { name: col, ty: if ty == "datetime" { "timestamp".into() } else { ty }, ..Column::default() } }, id));
                }
            }
            "add_reference" | "add_belongs_to" if c.args.len() > 1 => {
                if let (Some(name), Some(col)) = (word(cx, c.args[0]), word(cx, c.args[1])) {
                    let bare = named(cx, &c.args).iter().any(|a| a.0 == "index" && cx.text(a.1) == "false");
                    out.push((Define::Column { table: name, col: Column { name: col + "_id", ty: "integer".into(), indexed: !bare, ..Column::default() } }, id));
                }
            }
            _ => {}
        }
    }
    // `self.table_name = "x"`
    if path.contains("models/") {
        for c in classes(cx) {
            let said = t.subtree(c).find(|n| cx.kind(*n) == Kind::Assign && t.child(*n, Role::Target).is_some_and(|x| t.name(x) == "table_name"));
            if let Some(name) = said.and_then(|s| t.child(s, Role::Value)).and_then(|v| word(cx, v)) {
                out.push((Define::Model { model: t.name(c).to_owned(), table: name, maker: Maker::Rails }, c));
            }
        }
    }
}

fn laravel(cx: &Cx, out: &mut Out) {
    let t = cx.t;
    for id in 0..t.nodes.len() as NodeId {
        let Some(c) = cx.called(id).filter(|c| matches!(c.name, "create" | "table") && c.recv.is_some_and(|r| cx.text(r).ends_with("Schema"))) else { continue };
        let Some(name) = c.args.first().and_then(|a| word(cx, *a)) else { continue };
        let new = c.name == "create";
        let mut cols: Vec<Column> = Vec::new();
        let mut more: Vec<(Vec<String>, bool)> = Vec::new();
        for n in t.subtree(id).skip(1) {
            // The whole chain of one column.
            if cx.kind(n) != Kind::Call || cx.kind(cx.up[n as usize]) == Kind::Member {
                continue;
            }
            let s = steps(cx, n);
            let [root, kind, rest @ ..] = &s[..] else { continue };
            if !root.name.trim_start_matches('$').eq("table") && !root.name.contains("lueprint") {
                continue;
            }
            let words: Vec<String> = kind.args.iter().filter_map(|a| word(cx, *a)).collect();
            let has = |w: &str| rest.iter().any(|s| s.name == w);
            let time = |n: &str| Column { name: n.into(), ty: "timestamp".into(), ..Column::default() };
            match kind.name {
                "id" | "increments" | "bigIncrements" => cols.push(Column { name: words.first().cloned().unwrap_or("id".into()), ty: "integer".into(), primary: true, ..Column::default() }),
                "timestamps" | "timestampsTz" | "nullableTimestamps" => cols.extend([time("created_at"), time("updated_at")]),
                "softDeletes" => cols.push(time("deleted_at")),
                "index" | "unique" | "primary" => more.extend(kind.args.first().map(|a| (list(cx, *a), kind.name != "index"))),
                "morphs" | "nullableMorphs" | "uuidMorphs" | "ulidMorphs" => {
                    if let Some(w) = words.first() {
                        cols.extend(["type", "id"].map(|x| Column { name: format!("{w}_{x}"), ..Column::default() }));
                        more.push((vec![format!("{w}_type"), format!("{w}_id")], false));
                    }
                }
                "foreign" => more.extend(words.first().map(|w| (vec![w.clone()], false))),
                "dropColumn" | "dropIndex" | "dropForeign" | "dropUnique" | "renameColumn" | "engine" | "charset" | "comment" => {}
                _ => {
                    let Some(w) = words.first() else { continue };
                    let ty = if kind.name.contains("imestamp") || kind.name.contains("ate") { "timestamp".into() } else { kind.name.to_ascii_lowercase() };
                    cols.push(Column { name: w.clone(), ty, primary: has("primary"), unique: has("unique"), indexed: has("index") || has("constrained"), refers: w.strip_suffix("_id").map(str::to_owned), also: None });
                }
            }
        }
        if new {
            out.push((table(&name, cols, more.iter().filter(|m| m.1).cloned().collect()), id));
            out.push((Define::Model { model: name.clone(), table: name.clone(), maker: Maker::Laravel }, id));
        } else {
            out.extend(cols.into_iter().map(|col| (Define::Column { table: name.clone(), col }, id)));
        }
        out.extend(more.into_iter().filter(|m| !m.1 || !new).filter_map(|m| Some((index(&name, m.0, m.1)?, id))));
    }
}

/// The names that a member of a class has as columns, with their types.
fn members<'a>(cx: &Cx<'a>, c: NodeId) -> Vec<(NodeId, String, String)> {
    let t = cx.t;
    body(cx, c).filter_map(|s| {
        let name = match cx.kind(s) {
            Kind::Let | Kind::Assign => t.name(t.child(s, Role::Target)?).to_owned(),
            Kind::Function if t.node(s).is(sci_uast::flag::ACCESSOR) => t.name(s).to_owned(),
            _ => return None,
        };
        let ty = t.child(s, Role::Type).map_or(String::new(), |y| t.name(y).to_owned());
        Some((s, name, ty))
    }).collect()
}

fn csharp(cx: &Cx, c: NodeId, out: &mut Out) {
    let t = cx.t;
    let name = t.name(c).to_owned();
    let all = members(cx, c);
    // `DbSet<Order> Orders`
    for (s, field, ty) in &all {
        if let Some(model) = ty.strip_prefix("DbSet<").and_then(|x| x.strip_suffix('>')) {
            out.push((Define::Model { model: field.clone(), table: model.rsplit('.').next().unwrap_or(model).to_owned(), maker: Maker::Ef }, *s));
        }
    }
    let simple = |ty: &str| matches!(ty.trim_end_matches('?'), "int" | "long" | "string" | "Guid" | "DateTime" | "DateTimeOffset" | "DateOnly" | "bool" | "decimal" | "double" | "float" | "short" | "byte");
    let id = all.iter().any(|(_, n, _)| n == "Id" || *n == format!("{name}Id"));
    if !id || all.iter().any(|m| m.2.starts_with("DbSet<")) || name.ends_with("Dto") || name.ends_with("Request") || name.ends_with("Response") || name.ends_with("ViewModel") {
        return;
    }
    let cols = all.iter().filter(|m| simple(&m.2)).map(|(_, n, ty)| {
        let primary = n == "Id" || *n == format!("{name}Id");
        // By convention, a key to another entity has its index.
        let key = !primary && n.ends_with("Id") && all.iter().any(|m| format!("{}Id", m.1) == *n);
        Column { name: n.clone(), ty: if ty.starts_with("Date") { "timestamp".into() } else if ty.starts_with("bool") { "boolean".into() } else { ty.to_ascii_lowercase() }, primary, indexed: key, ..Column::default() }
    }).collect();
    out.push((table(&name, cols, Vec::new()), c));
    out.push((Define::Model { model: name.clone(), table: name.clone(), maker: Maker::Ef }, c));
    // `[Index(nameof(Email), IsUnique = true)]`
    for d in t.with_role(c, Role::Decorator).filter(|d| t.name(*d).ends_with("Index")) {
        let on: Vec<String> = t.with_role(d, Role::Arg).filter(|a| cx.kind(*a) != Kind::NamedArg).filter_map(|a| word(cx, a).or_else(|| cx.text(a).strip_prefix("nameof(").map(|x| x.trim_end_matches(')').rsplit('.').next().unwrap_or("").to_owned()))).collect();
        out.extend(index(&name, on, cx.text(d).contains("IsUnique")).map(|i| (i, d)));
    }
}

/// `builder.Entity<Order>().HasIndex(o => new { o.A, o.B })`
fn fluent(cx: &Cx, out: &mut Out) {
    let t = cx.t;
    for id in 0..t.nodes.len() as NodeId {
        let Some(c) = cx.called(id).filter(|c| matches!(c.name, "HasIndex" | "HasKey" | "HasAlternateKey")) else { continue };
        let recv = c.recv.map_or("", |r| cx.text(r));
        let inside = |s: &str, mark: &str| s.split_once(mark).and_then(|x| x.1.split('>').next()).map(|x| x.rsplit('.').next().unwrap_or(x).to_owned());
        let model = inside(recv, "Entity<").or_else(|| cx.above(id).find_map(|a| match cx.kind(a) {
            Kind::Call => cx.called(a).filter(|c| c.name.starts_with("Entity")).and_then(|_| inside(cx.text(a), "Entity<")),
            Kind::Function => t.with_role(a, Role::Param).find_map(|p| inside(cx.text(p), "EntityTypeBuilder<")),
            _ => None,
        }));
        let (Some(model), Some(arg)) = (model, c.args.first()) else { continue };
        let on: Vec<String> = t.subtree(*arg).filter(|n| cx.kind(*n) == Kind::Member).map(|n| t.name(n).to_owned()).chain(c.args.iter().filter_map(|a| word(cx, *a))).collect();
        let unique = c.name != "HasIndex" || cx.above(id).take(4).any(|a| cx.called(a).is_some_and(|c| c.name == "IsUnique"));
        out.extend(index(&model, on, unique).map(|i| (i, id)));
    }
}

fn gorm(cx: &Cx, c: NodeId, out: &mut Out) {
    let t = cx.t;
    let text = cx.text(c);
    if !text.contains("gorm:\"") && !text.contains("gorm.Model") {
        return;
    }
    let name = t.name(c).to_owned();
    let mut cols: Vec<Column> = Vec::new();
    let mut groups: std::collections::BTreeMap<(String, bool), Vec<String>> = Default::default();
    for l in text.lines().skip(1) {
        let l = l.trim();
        if l.starts_with("gorm.Model") {
            cols.push(Column { name: "id".into(), ty: "integer".into(), primary: true, ..Column::default() });
            cols.extend(["created_at", "updated_at"].map(|n| Column { name: n.into(), ty: "timestamp".into(), ..Column::default() }));
            cols.push(Column { name: "deleted_at".into(), ty: "timestamp".into(), indexed: true, ..Column::default() });
            continue;
        }
        let mut w = l.split_whitespace();
        let (Some(field), Some(ty)) = (w.next(), w.next()) else { continue };
        if !field.chars().next().is_some_and(char::is_uppercase) || !field.chars().all(char::is_alphanumeric) || ty.starts_with("[]") && ty != "[]byte" {
            continue;
        }
        let tag = l.split_once("gorm:\"").and_then(|x| x.1.split('"').next()).unwrap_or("");
        if tag == "-" || tag.contains("foreignKey") {
            continue;
        }
        let column = tag.split(';').find_map(|p| p.strip_prefix("column:")).map_or_else(|| snake(field), str::to_owned);
        let mut one = Column { name: column.clone(), ty: if ty.contains("time.Time") { "timestamp".into() } else { ty.trim_start_matches('*').to_ascii_lowercase() }, primary: tag.to_ascii_lowercase().contains("primarykey") || tag.contains("primary_key") || field == "ID", ..Column::default() };
        for p in tag.split(';') {
            let (key, value) = p.split_once(':').unwrap_or((p, ""));
            let unique = key.eq_ignore_ascii_case("uniqueIndex") || value.contains("unique");
            if key == "unique" {
                one.unique = true;
            } else if key.eq_ignore_ascii_case("index") || unique {
                let group = value.split(',').next().unwrap_or("").to_owned();
                if group.is_empty() {
                    (one.indexed, one.unique) = (true, one.unique || unique);
                } else {
                    groups.entry((group, unique)).or_default().push(column.clone());
                }
            }
        }
        cols.push(one);
    }
    let said = t.functions().find(|f| t.name(*f) == "TableName" && cx.text(*f).contains(&name)).and_then(|f| t.subtree(f).find_map(|n| word(cx, n)));
    let as_table = said.unwrap_or_else(|| name.clone());
    out.push((table(&as_table, cols, Vec::new()), c));
    out.extend(groups.into_iter().filter_map(|((_, unique), on)| Some((index(&as_table, on, unique)?, c))));
    out.push((Define::Model { model: name, table: as_table, maker: Maker::Gorm }, c));
}

pub fn snake(name: &str) -> String {
    crate::size::words(name).join("_")
}

fn typeorm(cx: &Cx, c: NodeId, out: &mut Out) {
    let t = cx.t;
    let decorators = |n: NodeId| t.with_role(n, Role::Decorator).map(|d| (d, t.name(d).to_owned(), t.with_role(d, Role::Arg).collect::<Vec<NodeId>>())).collect::<Vec<_>>();
    let own = decorators(c);
    if !own.iter().any(|d| d.1 == "Entity") {
        return;
    }
    let name = t.name(c).to_owned();
    let mut cols = Vec::new();
    let mut more = Vec::new();
    for s in body(cx, c) {
        let field = match cx.kind(s) {
            Kind::Let | Kind::Assign => t.child(s, Role::Target).map(|x| t.name(x).to_owned()),
            _ => None,
        };
        let Some(field) = field else { continue };
        let on = decorators(s);
        let has = |w: &str| on.iter().any(|d| d.1 == w);
        let kw: Vec<(String, NodeId)> = on.iter().flat_map(|d| named(cx, &d.2)).collect();
        let yes = |k: &str| kw.iter().any(|a| a.0 == k && truth(cx, a.1));
        let ty = t.child(s, Role::Type).map_or("", |y| t.name(y)).to_ascii_lowercase();
        if has("OneToMany") || has("ManyToMany") {
            continue;
        }
        if has("ManyToOne") || has("OneToOne") {
            cols.push(Column { name: format!("{field}Id"), ty: "integer".into(), unique: has("OneToOne"), indexed: has("Index"), refers: Some(ty), ..Column::default() });
        } else if on.iter().any(|d| d.1.contains("Column")) {
            let date = ty == "date" || on.iter().any(|d| d.1.contains("Date"));
            cols.push(Column { name: field, ty: if date { "timestamp".into() } else { ty }, primary: on.iter().any(|d| d.1.starts_with("Primary")), unique: yes("unique"), indexed: has("Index"), ..Column::default() });
        }
    }
    for d in own.iter().filter(|d| d.1 == "Index" || d.1 == "Unique") {
        if let Some(l) = d.2.iter().find(|a| cx.kind(**a) == Kind::List) {
            more.push((list(cx, *l), d.1 == "Unique" || cx.text(d.0).contains("unique: true")));
        }
    }
    let said = own.iter().find(|d| d.1 == "Entity").and_then(|d| d.2.first()).and_then(|a| word(cx, *a));
    let as_table = said.unwrap_or_else(|| name.clone());
    out.push((table(&as_table, cols, Vec::new()), c));
    out.extend(more.into_iter().filter_map(|m| Some((index(&as_table, m.0, m.1)?, c))));
    out.push((Define::Model { model: name, table: as_table, maker: Maker::TypeOrm }, c));
}

/// Drizzle and Mongoose: tables made by a call and held by a constant.
fn script(cx: &Cx, out: &mut Out) {
    let t = cx.t;
    let mut schemas: Vec<(String, String)> = Vec::new();
    for id in 0..t.nodes.len() as NodeId {
        let Some(c) = cx.called(id).filter(|c| c.name == "model" && c.args.len() > 1 || c.name == "model" && cx.text(id).contains("<")) else { continue };
        if let (Some(m), Some(s)) = (c.args.first().and_then(|a| word(cx, *a)), c.args.get(1).and_then(|a| last_name(cx, *a))) {
            schemas.push((s, m));
        }
    }
    for id in 0..t.nodes.len() as NodeId {
        let Some(c) = cx.called(id) else { continue };
        let up = cx.up[id as usize];
        let held = matches!(cx.kind(up), Kind::Let | Kind::Assign).then(|| t.child(up, Role::Target)).flatten().map(|x| t.name(x).to_owned());
        match c.name {
            "pgTable" | "mysqlTable" | "sqliteTable" if c.args.len() > 1 => {
                let Some(name) = word(cx, c.args[0]) else { continue };
                let cols = named(cx, &c.args[1..2]).into_iter().map(|(field, v)| {
                    let s = steps(cx, v);
                    let has = |w: &str| s.iter().any(|x| x.name == w);
                    let first = s.first().map_or("", |x| x.name).to_ascii_lowercase();
                    Column { name: field, ty: if first.starts_with("date") { "timestamp".into() } else { first }, primary: has("primaryKey"), unique: has("unique"), ..Column::default() }
                }).collect();
                out.push((table(&name, cols, Vec::new()), id));
                for n in c.args.get(2).map_or(0..0, |a| t.subtree(*a)) {
                    let Some(on) = cx.called(n).filter(|x| matches!(x.name, "on" | "using" | "primaryKey")) else { continue };
                    let cols: Vec<String> = on.args.iter().flat_map(|a| t.subtree(*a)).filter(|m| cx.kind(*m) == Kind::Member && t.node(*m).role != Role::Callee).map(|m| t.name(m).to_owned()).collect();
                    let unique = on.name == "primaryKey" || on.recv.is_some_and(|r| cx.text(r).contains("nique"));
                    out.extend(index(&name, cols, unique).map(|i| (i, n)));
                }
                if let Some(h) = held {
                    out.push((Define::Model { model: h, table: name, maker: Maker::Drizzle }, id));
                }
            }
            "Schema" if !c.args.is_empty() && t.node(id).is(sci_uast::flag::NEW) => {
                let Some(h) = held else { continue };
                let model = schemas.iter().find(|s| s.0 == h).map(|s| s.1.clone()).unwrap_or_else(|| { let n = h.trim_end_matches("Schema"); n[..1.min(n.len())].to_uppercase() + n.get(1..).unwrap_or("") });
                let mut cols = vec![Column { name: "_id".into(), primary: true, ..Column::default() }];
                for (field, v) in named(cx, &c.args[..1]) {
                    let kw = named(cx, &[cx.bare(v)]);
                    let yes = |k: &str| kw.iter().any(|a| a.0 == k && !matches!(cx.text(a.1), "false"));
                    let text = cx.text(v);
                    cols.push(Column { name: field, ty: if text.contains("Date") { "timestamp".into() } else if text.contains("Boolean") { "boolean".into() } else { String::new() }, unique: yes("unique"), indexed: yes("index"), refers: kw.iter().find(|a| a.0 == "ref").and_then(|a| word(cx, a.1)), ..Column::default() });
                }
                if c.args.get(1).is_some_and(|o| cx.text(*o).contains("timestamps")) {
                    cols.extend(["createdAt", "updatedAt"].map(|n| Column { name: n.into(), ty: "timestamp".into(), ..Column::default() }));
                }
                out.push((table(&model, cols, Vec::new()), id));
                // `userSchema.index({ email: 1, createdAt: -1 })`
                for n in cx.calls_of("index") {
                    let Some(i) = cx.called(n).filter(|i| i.recv.is_some_and(|r| cx.text(r) == h)) else { continue };
                    let Some(m) = i.args.first() else { continue };
                    let on = t.children(*m).filter_map(|e| entry(cx, e)).map(|e| e.0).collect();
                    out.extend(index(&model, on, i.args.get(1).is_some_and(|o| cx.text(*o).contains("unique: true"))).map(|x| (x, n)));
                }
                out.push((Define::Model { model: model.clone(), table: model, maker: Maker::Mongoose }, id));
            }
            _ => {}
        }
    }
    let _ = Op::None;
}
