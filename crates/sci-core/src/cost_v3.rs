//! Snapshot-local inputs for the six-unit analysis and repo-wide I/O N+1
//! detection. The caller owns the facts so measurements and closed-world
//! assumptions never leak between snapshots.
use crate::contract::Scope;
use crate::index::{
    module_paths, Corpus, CostFinding, Interval, IoKind, IoSite, IoSummary, LoopCall,
};
use sci_cost::v3::{
    analyze_v3, load_embedded, tags, Bound, CatalogV3, Cause, Cost6, Expr, Facts, ReportV3,
    SiteKey, Unit6,
};
use sci_ir::{Language, ModuleIr, Span};
use sci_sql::{
    apply_ddl, classify_query, extract_prisma, extract_sqlalchemy, extract_typeorm, Dialect,
    Schema, SqlError, SqlExternalCosts, SqlFindingKind,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub enum Definition {
    Ddl(Dialect),
    SqlAlchemy,
    TypeOrm,
    Prisma,
}

/// Apply declarations in migration order. On failure discard the partial schema.
pub fn schema(inputs: &[(Definition, &str)]) -> Result<Schema, SqlError> {
    let mut schema = Schema::default();
    for (i, &(kind, text)) in inputs.iter().enumerate() {
        let span = Span {
            file: i as u32,
            start: 0,
            end: text.len() as u64,
        };
        match kind {
            Definition::Ddl(d) => apply_ddl(&mut schema, d, text, span),
            Definition::SqlAlchemy => extract_sqlalchemy(&mut schema, text, span),
            Definition::TypeOrm => extract_typeorm(&mut schema, text, span),
            Definition::Prisma => extract_prisma(&mut schema, text, span),
        }?;
    }
    Ok(schema)
}

#[derive(Default)]
pub struct Inputs {
    pub facts: Facts,
    pub external: SqlExternalCosts,
    pub diagnostics: Vec<Value>,
}

fn is_batched_method(method: &str) -> bool {
    matches!(
        method,
        "executemany"
            | "execute_values"
            | "execute_batch"
            | "createMany"
            | "updateMany"
            | "deleteMany"
    )
}

fn driver(name: &str) -> bool {
    let name = name.trim();
    if matches!(
        name,
        "db.execute"
            | "session.execute"
            | "cursor.execute"
            | "connection.execute"
            | "conn.execute"
            | "cur.execute"
            | "tx.execute"
            | "txn.execute"
            | "pool.execute"
            | "db.executescript"
            | "conn.executescript"
            | "connection.executescript"
            | "session.scalars"
            | "session.scalar"
            | "db.query"
            | "conn.query"
            | "connection.query"
            | "pool.query"
            | "session.query"
            | "self.conn.execute"
            | "self._conn.execute"
            | "self.db.execute"
            | "self._db.execute"
    ) {
        return true;
    }
    if let Some((recv, method)) = name.rsplit_once('.') {
        let leaf = recv.rsplit('.').next().unwrap_or(recv);
        return matches!(
            leaf,
            "db" | "conn"
                | "connection"
                | "cursor"
                | "cur"
                | "session"
                | "tx"
                | "txn"
                | "pool"
                | "_conn"
                | "_db"
                | "_cursor"
        ) && matches!(
            method,
            "execute" | "executescript" | "query" | "scalars" | "scalar"
        );
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SqlArg {
    Static(String),
    DynamicSql(String),
}

impl SqlArg {
    fn text(&self) -> &str {
        match self {
            Self::Static(s) | Self::DynamicSql(s) => s,
        }
    }
}

fn starts_with_sql_verb(text: &str) -> bool {
    let trimmed = text.trim_start();
    let upper: String = trimmed
        .chars()
        .take(12)
        .flat_map(char::to_uppercase)
        .collect();
    [
        "SELECT", "INSERT", "UPDATE", "DELETE", "WITH", "REPLACE", "MERGE", "PRAGMA",
    ]
    .iter()
    .any(|verb| {
        upper.strip_prefix(verb).is_some_and(|rest| {
            rest.is_empty()
                || rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '(' || c == '*')
        })
    })
}

fn unquote_string_literal(raw: &str) -> Option<(String, bool)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // Check Python string prefixes (`r`, `b`, `u`, `f` in any 1-2 char combo).
    let mut prefix_len = 0usize;
    let bytes = s.as_bytes();
    while prefix_len < bytes.len()
        && prefix_len < 2
        && matches!(
            bytes[prefix_len],
            b'r' | b'R' | b'f' | b'F' | b'b' | b'B' | b'u' | b'U'
        )
    {
        if bytes
            .get(prefix_len + 1)
            .is_some_and(|b| matches!(b, b'\'' | b'"' | b'r' | b'R' | b'f' | b'F' | b'b' | b'B'))
        {
            prefix_len += 1;
        } else {
            break;
        }
    }
    let prefix = &s[..prefix_len];
    let is_fstring = prefix.contains(['f', 'F']);
    let body = &s[prefix_len..];
    if let Some(inner) = body
        .strip_prefix("\"\"\"")
        .and_then(|b| b.strip_suffix("\"\"\""))
        .or_else(|| body.strip_prefix("'''").and_then(|b| b.strip_suffix("'''")))
    {
        let dynamic = is_fstring && inner.contains('{');
        return Some((inner.to_owned(), dynamic));
    }
    if let Some(inner) = body.strip_prefix('`').and_then(|b| b.strip_suffix('`')) {
        let dynamic = inner.contains("${");
        return Some((inner.to_owned(), dynamic));
    }
    // Rust raw strings: r#"..."# or r"..."
    if let Some(rest) = body.strip_prefix('r') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        let after = &rest[hashes..];
        if let Some(after_quote) = after.strip_prefix('"') {
            let suffix = format!("\"{}", "#".repeat(hashes));
            if let Some(inner) = after_quote.strip_suffix(&suffix) {
                return Some((inner.to_owned(), false));
            }
        }
    }
    let quote = body.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let inner = body.strip_prefix(quote)?.strip_suffix(quote)?;
    let dynamic = is_fstring && inner.contains('{');
    Some((inner.to_owned(), dynamic))
}

fn extract_sql_arg(text: &str) -> Option<SqlArg> {
    let s = text.trim();
    if let Some((inner, dynamic)) = unquote_string_literal(s) {
        if !dynamic && !inner.contains('\\') {
            return Some(SqlArg::Static(inner));
        }
        return starts_with_sql_verb(&inner).then_some(SqlArg::DynamicSql(inner));
    }
    None
}

// Reject interpolation, escaped text, and dynamic arguments for strict static analysis.
fn literal(text: &str) -> Option<&str> {
    let s = text.trim();
    let quote = s.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let sql = s.strip_prefix(quote)?.strip_suffix(quote)?;
    (!sql.contains([quote, '\\'])).then_some(sql)
}

impl Inputs {
    /// Recognize conventional driver names and use IR call identities for
    /// propagation. Dynamic queries retain an unknown row count.
    pub fn python(module: &ModuleIr, source: &str, schema: &Schema, dialect: Dialect) -> Self {
        let parsed = sci_frontend_py::PythonFrontend::new().parse("input.py", source);
        Self::parsed(module, &parsed, schema, dialect)
    }

    pub fn parsed(
        module: &ModuleIr,
        parsed: &sci_frontend_py::ParsedPython,
        schema: &Schema,
        dialect: Dialect,
    ) -> Self {
        let source = parsed.source();
        let root = parsed.tree().root_node();
        let mut inputs = Self::default();
        for f in &module.functions {
            let Some(file) = module.files.iter().find(|file| file.id == f.span.file) else {
                continue;
            };
            for inst in f
                .blocks
                .iter()
                .flat_map(|b| &b.insts)
                .filter(|i| i.opcode.ends_with("call") || i.opcode.ends_with("call_opaque"))
            {
                // The outer fetchall() and the inner execute() share a start
                // offset. Resolve the callee on the exact IR span.
                let Some(call) = root
                    .descendant_for_byte_range(inst.span.start as usize, inst.span.end as usize)
                else {
                    continue;
                };
                let (Some(callee), Some(arguments)) = (
                    call.child_by_field_name("function"),
                    call.child_by_field_name("arguments"),
                ) else {
                    continue;
                };
                let name = &source[callee.byte_range()];
                let first = arguments.named_child(0);
                let key = SiteKey {
                    module: file.path.clone(),
                    function: f.id,
                    inst: inst.id,
                };
                // Keep shadowed names and other local functions in the IR graph.
                if f.calls
                    .iter()
                    .find(|c| c.inst == inst.id)
                    .and_then(|c| c.targets.value())
                    .is_some_and(|targets| targets.iter().any(|t| t.function.is_some()))
                {
                    continue;
                }
                if let Some(arg) = first.filter(|arg| {
                    arg.kind() == "identifier"
                        && matches!(name, "sum" | "sorted" | "len" | "all" | "any")
                }) {
                    let symbol = format!("len({})", &source[arg.byte_range()]);
                    inputs
                        .facts
                        .sizes
                        .entry(key.clone())
                        .or_default()
                        .insert("len(arg0)".into(), Expr::size(symbol));
                }
                let wraps_sql = name == "text"
                    && call
                        .parent()
                        .and_then(|p| p.parent())
                        .and_then(|p| p.child_by_field_name("function"))
                        .is_some_and(|c| driver(&source[c.byte_range()]));
                let buffered = callee
                    .child_by_field_name("attribute")
                    .is_some_and(|a| matches!(&source[a.byte_range()], "fetchall" | "fetchone"))
                    && callee
                        .child_by_field_name("object")
                        .and_then(|o| o.child_by_field_name("function"))
                        .is_some_and(|c| driver(&source[c.byte_range()]));
                if wraps_sql || buffered {
                    // Local SQL construction and buffered result consumption.
                    let mut local = Cost6::unknown(Cause::Unsupported);
                    local.db_roundtrips = Bound::zero();
                    local.http_roundtrips = Bound::zero();
                    local.sql_rows_scanned = Bound::zero();
                    inputs.external.register_query(key, local);
                    continue;
                }
                let method = name.rsplit('.').next().unwrap_or(name);
                let sql_arg = first.and_then(|mut arg| {
                    if arg
                        .child_by_field_name("function")
                        .is_some_and(|c| &source[c.byte_range()] == "text")
                    {
                        arg = arg
                            .child_by_field_name("arguments")
                            .and_then(|a| a.named_child(0))?;
                    }
                    extract_sql_arg_from_slice(source, arg.kind(), arg.start_byte(), arg.end_byte())
                });
                let is_sql_method = matches!(
                    method,
                    "execute" | "executescript" | "query" | "scalars" | "scalar"
                );
                // Keep `execute_values` in `Inputs::parsed` so `db_roundtrips`
                // accurately accounts for its single batched roundtrip.
                let is_db_site = driver(name)
                    || name.trim() == "execute_values"
                    || (is_sql_method
                        && sql_arg
                            .as_ref()
                            .is_some_and(|arg| starts_with_sql_verb(arg.text())));
                match name.trim() {
                    "http.get"
                    | "http.post"
                    | "requests.get"
                    | "requests.post"
                    | "httpx.get"
                    | "httpx.post"
                    | "urllib.request.urlopen" => {
                        inputs.facts.sources.insert(key, vec![tags::HTTP.into()]);
                    }
                    _ if is_db_site => {
                        let labels = inputs.facts.sources.entry(key.clone()).or_default();
                        labels.push(tags::DB.into());
                        let Some(sql_arg) = sql_arg else {
                            // Fall back to strict single-quoted literal helper if needed.
                            let Some(arg) = first else { continue };
                            let Some(sql) = literal(&source[arg.byte_range()]) else {
                                continue;
                            };
                            classify_and_attach(
                                sql,
                                dialect,
                                schema,
                                key,
                                labels,
                                &mut inputs.external,
                                &mut inputs.diagnostics,
                            );
                            continue;
                        };
                        match sql_arg {
                            SqlArg::Static(sql) => {
                                classify_and_attach(
                                    &sql,
                                    dialect,
                                    schema,
                                    key,
                                    labels,
                                    &mut inputs.external,
                                    &mut inputs.diagnostics,
                                );
                            }
                            SqlArg::DynamicSql(sql) => {
                                inputs.diagnostics.push(json!({
                                    "site": key,
                                    "kind": "DynamicSql",
                                    "preview": sql.chars().take(80).collect::<String>(),
                                }));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        inputs
    }

    pub fn analyze(&self, module: &ModuleIr, catalog: &CatalogV3) -> ReportV3 {
        analyze_v3(
            std::slice::from_ref(module),
            &self.facts,
            catalog,
            &self.external,
        )
    }
}

fn classify_and_attach(
    sql: &str,
    dialect: Dialect,
    schema: &Schema,
    key: SiteKey,
    labels: &mut Vec<String>,
    external: &mut SqlExternalCosts,
    diagnostics: &mut Vec<Value>,
) {
    match classify_query(sql, dialect, schema, false) {
        Ok((_, findings)) => {
            for finding in findings {
                if finding.kind == SqlFindingKind::UnpaginatedRead {
                    labels.push(tags::PLURAL.into());
                }
                diagnostics.push(json!({
                    "site": key,
                    "table": finding.table,
                    "kind": format!("{:?}", finding.kind),
                }));
            }
            if external
                .analyze_site(key.clone(), sql, dialect, schema)
                .is_err()
            {
                external.0.remove(&key);
            }
        }
        Err(e) => diagnostics.push(json!({"site": key, "error": e.to_string()})),
    }
}

fn extract_sql_arg_from_slice(
    source: &str,
    kind: &str,
    start: usize,
    end: usize,
) -> Option<SqlArg> {
    let raw = source.get(start..end)?;
    if kind == "concatenated_string" {
        return parse_python_concatenated_sql(raw);
    }
    if kind == "binary_expression" || kind == "binary_operator" {
        let first = raw.split('+').next()?.trim();
        let parsed = extract_sql_arg(first)?;
        return starts_with_sql_verb(parsed.text())
            .then_some(SqlArg::DynamicSql(parsed.text().to_owned()));
    }
    extract_sql_arg(raw)
}

fn parse_python_concatenated_sql(raw: &str) -> Option<SqlArg> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut joined = String::new();
    let mut dynamic = false;
    while i < bytes.len() {
        while i < bytes.len()
            && (bytes[i].is_ascii_whitespace()
                || bytes[i] == b'\\'
                || bytes[i] == b'('
                || bytes[i] == b')')
        {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b'\'' | b'"') {
            if !matches!(
                bytes[i],
                b'r' | b'R' | b'f' | b'F' | b'b' | b'B' | b'u' | b'U'
            ) {
                return (!joined.is_empty() && starts_with_sql_verb(&joined))
                    .then_some(SqlArg::DynamicSql(joined));
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        let is_triple = bytes.get(i + 1) == Some(&quote) && bytes.get(i + 2) == Some(&quote);
        if is_triple {
            i += 3;
            let delim = if quote == b'"' { "\"\"\"" } else { "'''" };
            let rest = &raw[i..];
            let end_rel = rest.find(delim)?;
            i += end_rel + 3;
        } else {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
        }
        if let Some((part, part_dyn)) = unquote_string_literal(&raw[start..i]) {
            if part_dyn {
                dynamic = true;
            }
            joined.push_str(&part);
        } else {
            dynamic = true;
        }
    }
    if joined.is_empty() {
        return None;
    }
    if dynamic {
        starts_with_sql_verb(&joined).then_some(SqlArg::DynamicSql(joined))
    } else {
        Some(SqlArg::Static(joined))
    }
}

pub fn analyze_python(
    path: &str,
    source: &str,
    schema: &Schema,
    dialect: Dialect,
) -> Result<ReportV3, String> {
    let parsed = sci_frontend_py::PythonFrontend::new().parse(path, source);
    let module = parsed.lower();
    let inputs = Inputs::parsed(&module, &parsed, schema, dialect);
    Ok(inputs.analyze(&module, load_embedded().map_err(|e| e.to_string())?))
}

// Expr and SiteKey maps have structural keys. Use the canonical expression
// printer and explicit site records at the JSON boundary.
pub(crate) fn units(cost: &Cost6) -> Value {
    let mut result = json!({});
    for u in Unit6::ALL {
        let b = cost.get(u);
        result[u.name()] = json!({"upper":b.expr().map(ToString::to_string),"conditions":b.conditions(),"unknown":b.cause()});
    }
    result
}

// ---------------------------------------------------------------------------
// Fast CST-based I/O extraction (Python, TS/JS, Go, Rust) and repo-wide
// interprocedural N+1 detection.

const DB_IMPORT_MARKERS: &[&str] = &[
    "sqlite3",
    "psycopg",
    "sqlalchemy",
    "asyncpg",
    "aiosqlite",
    "pymysql",
    "mysql",
    "django.db",
    "peewee",
    "tortoise",
    "duckdb",
    "sqlmodel",
    "better-sqlite3",
    "prisma",
    "@prisma/client",
    "typeorm",
    "knex",
    "drizzle-orm",
    "sequelize",
    "kysely",
    "\"pg\"",
    "'pg'",
    "database/sql",
    "pgx",
    "sqlx",
    "gorm",
    "go-sqlite3",
    "modernc.org/sqlite",
    "rusqlite",
    "diesel",
    "tokio_postgres",
    "sea_orm",
];

const DB_TYPE_HINTS: &[&str] = &[
    "Connection",
    "Cursor",
    "Session",
    "AsyncSession",
    "Pool",
    "sql.DB",
    "sql.Tx",
    "PrismaClient",
    "DataSource",
    "EntityManager",
    "PgPool",
    "SqlitePool",
];

fn has_db_context(imports: &BTreeSet<String>, source: &str, language: Language) -> bool {
    if imports.iter().any(|imp| {
        DB_IMPORT_MARKERS.iter().any(|marker| {
            imp.contains(marker)
                || (matches!(language, Language::TypeScript | Language::JavaScript)
                    && (imp == "pg" || imp.ends_with("/pg")))
        })
    }) {
        return true;
    }
    // Check raw source import lines for `sqlite3`/`sqlalchemy`/etc. because
    // `FileRecord::imports` for Python stores top module names like `sqlite3`
    // or `django.db`.
    imports.iter().any(|imp| {
        matches!(
            imp.as_str(),
            "pg" | "postgres" | "sqlite" | "sqlite3" | "sqlx" | "rusqlite" | "prisma"
        )
    }) || (source.contains("database/sql") && language == Language::Go)
}

fn is_db_receiver_leaf(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let leaf = lower
        .rsplit('.')
        .next()
        .unwrap_or(&lower)
        .trim_start_matches(['&', '*', '_']);
    matches!(
        leaf,
        "db" | "conn"
            | "connection"
            | "cursor"
            | "cur"
            | "session"
            | "tx"
            | "txn"
            | "pool"
            | "sqlite"
            | "pg"
            | "psql"
            | "knex"
            | "prisma"
            | "em"
            | "database"
            | "repo"
            | "client"
    )
}

fn has_db_receiver_segment(recv: &str) -> bool {
    recv.split('.').any(|seg| {
        let s = seg
            .trim()
            .trim_start_matches(['&', '*', '_'])
            .to_ascii_lowercase();
        matches!(
            s.as_str(),
            "prisma"
                | "db"
                | "conn"
                | "connection"
                | "cursor"
                | "cur"
                | "session"
                | "tx"
                | "txn"
                | "pool"
                | "knex"
                | "em"
        )
    })
}

fn is_sql_method_rule_a(method: &str) -> bool {
    matches!(
        method,
        "execute"
            | "executescript"
            | "query"
            | "query_row"
            | "query_one"
            | "query_all"
            | "query_opt"
            | "query_map"
            | "query_as"
            | "raw"
            | "rawQuery"
            | "queryRaw"
            | "executeRaw"
            | "prepare"
            | "Query"
            | "QueryRow"
            | "Exec"
            | "QueryContext"
            | "QueryRowContext"
            | "ExecContext"
            | "Prepare"
    )
}

fn is_sql_method_rule_b(method: &str) -> bool {
    matches!(
        method,
        "execute"
            | "executescript"
            | "query"
            | "Query"
            | "QueryRow"
            | "Exec"
            | "QueryContext"
            | "QueryRowContext"
            | "ExecContext"
            | "scalars"
            | "scalar"
            | "findUnique"
            | "findFirst"
            | "findMany"
            | "findOne"
            | "findOneBy"
            | "findBy"
            | "findAndCount"
            | "count"
            | "aggregate"
            | "create"
            | "update"
            | "upsert"
            | "delete"
    )
}

fn is_http_call(callee: &str, language: Language) -> bool {
    match language {
        Language::Python => matches!(
            callee,
            "requests.get"
                | "requests.post"
                | "requests.put"
                | "requests.patch"
                | "requests.delete"
                | "requests.request"
                | "httpx.get"
                | "httpx.post"
                | "httpx.put"
                | "httpx.patch"
                | "httpx.delete"
                | "httpx.request"
                | "urllib.request.urlopen"
        ),
        Language::TypeScript | Language::JavaScript => matches!(
            callee,
            "axios.get"
                | "axios.post"
                | "axios.put"
                | "axios.patch"
                | "axios.delete"
                | "fetch"
                | "globalThis.fetch"
        ),
        Language::Go => matches!(callee, "http.Get" | "http.Post" | "http.Head"),
        Language::Rust => callee == "reqwest::get" || callee.ends_with("::reqwest::get"),
        _ => false,
    }
}

fn sql_dialect_for(language: Language) -> Dialect {
    match language {
        Language::Python => Dialect::SQLite,
        _ => Dialect::Generic,
    }
}

fn is_aggregate_query(sql: &str) -> bool {
    let upper = sql.to_ascii_uppercase();
    upper.contains("COUNT(")
        || upper.contains("SUM(")
        || upper.contains("AVG(")
        || upper.contains("MIN(")
        || upper.contains("MAX(")
        || upper.trim_start().starts_with("PRAGMA")
}

fn is_fn_node(kind: &str) -> bool {
    matches!(
        kind,
        "function_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "function"
            | "generator_function"
            | "arrow_function"
            | "method_definition"
            | "method_declaration"
            | "func_literal"
            | "function_item"
            | "closure_expression"
            | "lambda"
    )
}

fn is_loop_node(kind: &str) -> bool {
    matches!(
        kind,
        "for_statement"
            | "for_in_statement"
            | "while_statement"
            | "do_statement"
            | "for_expression"
            | "while_expression"
            | "loop_expression"
            | "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression"
    )
}

fn extract_identifiers(text: &str, out: &mut BTreeSet<String>) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &text[start..i];
            if !matches!(
                ident,
                "for"
                    | "in"
                    | "if"
                    | "else"
                    | "and"
                    | "or"
                    | "not"
                    | "None"
                    | "True"
                    | "False"
                    | "let"
                    | "const"
                    | "var"
                    | "mut"
                    | "range"
                    | "enumerate"
                    | "zip"
                    | "str"
                    | "int"
                    | "float"
                    | "bool"
                    | "list"
                    | "dict"
                    | "set"
                    | "len"
                    | "self"
                    | "cls"
                    | "this"
                    | "_"
            ) {
                out.insert(ident.to_owned());
            }
        } else {
            i += 1;
        }
    }
}

fn extract_arg_vars(raw_args: &str, out: &mut BTreeSet<String>) {
    // Extract identifiers outside plain string literals, plus identifiers
    // inside `{...}` interpolations of f-strings and `${...}` template strings.
    let bytes = raw_args.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' || b == b'"' || b == b'`' {
            let quote = b;
            let is_interp = b == b'`'
                || (i > 0 && matches!(bytes[i - 1], b'f' | b'F'))
                || (i > 1
                    && matches!(bytes[i - 2], b'f' | b'F')
                    && matches!(bytes[i - 1], b'r' | b'R'));
            let is_triple = bytes.get(i + 1) == Some(&quote) && bytes.get(i + 2) == Some(&quote);
            i += if is_triple { 3 } else { 1 };
            let mut brace_depth = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if is_triple
                    && bytes[i] == quote
                    && bytes.get(i + 1) == Some(&quote)
                    && bytes.get(i + 2) == Some(&quote)
                {
                    i += 3;
                    break;
                }
                if !is_triple && bytes[i] == quote {
                    i += 1;
                    break;
                }
                if is_interp && bytes[i] == b'{' {
                    brace_depth += 1;
                    let start = i + 1;
                    i += 1;
                    while i < bytes.len() && brace_depth > 0 {
                        if bytes[i] == b'{' {
                            brace_depth += 1;
                        } else if bytes[i] == b'}' {
                            brace_depth -= 1;
                            if brace_depth == 0 {
                                extract_identifiers(&raw_args[start..i], out);
                                break;
                            }
                        }
                        i += 1;
                    }
                }
                i += 1;
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &raw_args[start..i];
            if !matches!(
                ident,
                "None"
                    | "True"
                    | "False"
                    | "null"
                    | "undefined"
                    | "true"
                    | "false"
                    | "text"
                    | "str"
                    | "int"
                    | "float"
                    | "bool"
                    | "self"
                    | "cls"
                    | "this"
            ) {
                out.insert(ident.to_owned());
            }
            continue;
        }
        i += 1;
    }
}

fn text_of(source: &str, start: usize, end: usize) -> &str {
    source.get(start..end).unwrap_or_default()
}

/// Single-pass CST extraction of direct DB/HTTP I/O sites and loop-scoped
/// calls for Python, TypeScript/JavaScript, Go, and Rust.
pub(crate) fn extract_io_summaries(
    _path: &str,
    source: &str,
    language: Language,
    tree: &sci_frontend_ts::Tree,
    fn_spans: &[(u32, Interval, String)],
    imports: &BTreeSet<String>,
) -> BTreeMap<u32, IoSummary> {
    let mut out: BTreeMap<u32, IoSummary> = BTreeMap::new();
    let has_db_imp = has_db_context(imports, source, language);
    let dialect = sql_dialect_for(language);
    let empty_schema = Schema::default();
    let by_span: BTreeMap<(usize, usize), (u32, &str)> = fn_spans
        .iter()
        .map(|(id, span, name)| ((span.0 as usize, span.1 as usize), (*id, name.as_str())))
        .collect();
    let by_start: BTreeMap<usize, (u32, &str)> = fn_spans
        .iter()
        .map(|(id, span, name)| (span.0 as usize, (*id, name.as_str())))
        .collect();

    struct FnFrame {
        id: u32,
        class_prefix: Option<String>,
        has_db_param: bool,
        loop_depth: u8,
        loop_vars: Vec<BTreeSet<String>>,
    }

    enum Event<N> {
        Enter(N),
        EnterLoop(BTreeSet<String>),
        ExitFn,
        ExitLoop,
    }

    let mut stack = vec![Event::Enter(tree.root_node())];
    let mut frames: Vec<FnFrame> = Vec::new();
    while let Some(ev) = stack.pop() {
        match ev {
            Event::EnterLoop(vars) => {
                if let Some(frame) = frames.last_mut() {
                    frame.loop_depth = frame.loop_depth.saturating_add(1);
                    frame.loop_vars.push(vars);
                }
            }
            Event::ExitFn => {
                frames.pop();
            }
            Event::ExitLoop => {
                if let Some(frame) = frames.last_mut() {
                    frame.loop_depth = frame.loop_depth.saturating_sub(1);
                    frame.loop_vars.pop();
                }
            }
            Event::Enter(node) => {
                let kind = node.kind();
                let start = node.start_byte();
                let end = node.end_byte();

                if is_fn_node(kind) {
                    if let Some(&(id, name)) =
                        by_span.get(&(start, end)).or_else(|| by_start.get(&start))
                    {
                        let class_prefix = name.rsplit_once('.').map(|(c, _)| c.to_owned());
                        let param_text = node
                            .child_by_field_name("parameters")
                            .or_else(|| node.child_by_field_name("params"))
                            .map(|p| text_of(source, p.start_byte(), p.end_byte()))
                            .unwrap_or("");
                        let has_db_param =
                            DB_TYPE_HINTS.iter().any(|hint| param_text.contains(hint));
                        frames.push(FnFrame {
                            id,
                            class_prefix,
                            has_db_param,
                            loop_depth: 0,
                            loop_vars: Vec::new(),
                        });
                        stack.push(Event::ExitFn);
                        for i in (0..node.child_count()).rev() {
                            if let Some(child) = node.child(i) {
                                stack.push(Event::Enter(child));
                            }
                        }
                        continue;
                    }
                    // Unindexed nested closure/lambda: do not inherit outer loop depth.
                    frames.push(FnFrame {
                        id: 0,
                        class_prefix: None,
                        has_db_param: false,
                        loop_depth: 0,
                        loop_vars: Vec::new(),
                    });
                    stack.push(Event::ExitFn);
                    for i in (0..node.child_count()).rev() {
                        if let Some(child) = node.child(i) {
                            stack.push(Event::Enter(child));
                        }
                    }
                    continue;
                }

                if is_loop_node(kind) {
                    if let Some(frame) = frames.last_mut() {
                        let mut vars = BTreeSet::new();
                        if let Some(left) = node.child_by_field_name("left") {
                            extract_identifiers(
                                text_of(source, left.start_byte(), left.end_byte()),
                                &mut vars,
                            );
                        }
                        if let Some(pat) = node.child_by_field_name("pattern") {
                            extract_identifiers(
                                text_of(source, pat.start_byte(), pat.end_byte()),
                                &mut vars,
                            );
                        }
                        if let Some(init) = node.child_by_field_name("initializer") {
                            extract_identifiers(
                                text_of(source, init.start_byte(), init.end_byte()),
                                &mut vars,
                            );
                        }
                        // Python comprehensions keep loop vars in `for_in_clause`.
                        if matches!(
                            kind,
                            "list_comprehension"
                                | "set_comprehension"
                                | "dictionary_comprehension"
                                | "generator_expression"
                        ) {
                            for i in 0..node.named_child_count() {
                                if let Some(ch) = node.named_child(i) {
                                    if ch.kind() == "for_in_clause" {
                                        if let Some(left) = ch.child_by_field_name("left") {
                                            extract_identifiers(
                                                text_of(source, left.start_byte(), left.end_byte()),
                                                &mut vars,
                                            );
                                        }
                                    }
                                }
                            }
                            frame.loop_depth = frame.loop_depth.saturating_add(1);
                            frame.loop_vars.push(vars);
                            stack.push(Event::ExitLoop);
                            for i in (0..node.child_count()).rev() {
                                if let Some(child) = node.child(i) {
                                    stack.push(Event::Enter(child));
                                }
                            }
                            continue;
                        }
                        // Go `for k, v := range xs` keeps its range clause in `range_clause`.
                        for i in 0..node.named_child_count() {
                            if let Some(ch) = node.named_child(i) {
                                if ch.kind() == "range_clause" {
                                    if let Some(left) = ch.child_by_field_name("left") {
                                        extract_identifiers(
                                            text_of(source, left.start_byte(), left.end_byte()),
                                            &mut vars,
                                        );
                                    }
                                }
                            }
                        }
                        // Only increment loop_depth when descending into the loop body,
                        // so `for x in conn.execute('SELECT ...'):` does not falsely flag
                        // the loop header iterable expression.
                        if let Some(body_node) = node.child_by_field_name("body") {
                            let body_range = (body_node.start_byte(), body_node.end_byte());
                            // LIFO: pop order is non-body (header/else) -> EnterLoop -> body -> ExitLoop.
                            stack.push(Event::ExitLoop);
                            stack.push(Event::Enter(body_node));
                            stack.push(Event::EnterLoop(vars));
                            for i in (0..node.child_count()).rev() {
                                if let Some(child) = node.child(i) {
                                    if (child.start_byte(), child.end_byte()) != body_range {
                                        stack.push(Event::Enter(child));
                                    }
                                }
                            }
                            continue;
                        }
                    }
                }

                // Track loop-local variable assignments so derived IDs like
                // `campaign_id = str(campaign[0])` count as loop-variant.
                if let Some(frame) = frames.last_mut() {
                    if frame.loop_depth > 0
                        && matches!(
                            kind,
                            "assignment"
                                | "assignment_expression"
                                | "short_var_declaration"
                                | "variable_declarator"
                                | "let_declaration"
                        )
                    {
                        if let Some(left) = node
                            .child_by_field_name("left")
                            .or_else(|| node.child_by_field_name("name"))
                            .or_else(|| node.child_by_field_name("pattern"))
                        {
                            if let Some(top) = frame.loop_vars.last_mut() {
                                extract_identifiers(
                                    text_of(source, left.start_byte(), left.end_byte()),
                                    top,
                                );
                            }
                        }
                    }
                }

                // Check Rust `sqlx::query!` / `sqlx::query_as!` macros.
                if language == Language::Rust && kind == "macro_invocation" {
                    if let Some(frame) = frames.last().filter(|f| f.id != 0) {
                        let macro_name = node
                            .child_by_field_name("macro")
                            .map(|m| text_of(source, m.start_byte(), m.end_byte()).trim())
                            .unwrap_or("");
                        let leaf = macro_name.rsplit("::").next().unwrap_or(macro_name);
                        if macro_name.contains("sqlx::query")
                            || (has_db_imp && leaf.starts_with("query"))
                        {
                            let tokens = node
                                .child_by_field_name("tokens")
                                .or_else(|| {
                                    (0..node.named_child_count())
                                        .filter_map(|i| node.named_child(i))
                                        .find(|c| c.kind() == "token_tree")
                                })
                                .map(|t| text_of(source, t.start_byte(), t.end_byte()))
                                .unwrap_or("");
                            let inner_args =
                                tokens.trim().trim_start_matches('(').trim_end_matches(')');
                            let first_arg = inner_args.split(',').next().unwrap_or("");
                            let sql_arg = extract_sql_arg(first_arg);
                            let in_loop = frame.loop_depth > 0;
                            let mut vars = BTreeSet::new();
                            extract_arg_vars(inner_args, &mut vars);
                            let invariant = in_loop
                                && !frame
                                    .loop_vars
                                    .iter()
                                    .any(|lv| vars.iter().any(|v| lv.contains(v)));
                            let (demonstrated, unpaginated, sql_finding) = match &sql_arg {
                                Some(SqlArg::Static(sql)) => {
                                    let unpag = !is_aggregate_query(sql)
                                        && classify_query(sql, dialect, &empty_schema, false)
                                            .ok()
                                            .is_some_and(|(_, fs)| {
                                                fs.iter().any(|f| {
                                                    f.kind == SqlFindingKind::UnpaginatedRead
                                                })
                                            });
                                    (
                                        starts_with_sql_verb(sql),
                                        unpag,
                                        unpag.then(|| "UnpaginatedRead".to_owned()),
                                    )
                                }
                                Some(SqlArg::DynamicSql(_)) => (true, false, None),
                                None => (false, false, None),
                            };
                            out.entry(frame.id).or_default().direct.push(IoSite {
                                span: Interval(start as u64, end as u64),
                                kind: IoKind::Db,
                                in_loop,
                                loop_depth: frame.loop_depth,
                                demonstrated,
                                invariant,
                                unpaginated,
                                label: macro_name.to_owned(),
                                sql_finding,
                            });
                        }
                    }
                }

                // Check call expressions across Python / TS / JS / Go / Rust.
                if matches!(kind, "call" | "call_expression") {
                    if let Some(frame) = frames.last().filter(|f| f.id != 0) {
                        let effective_depth = frame.loop_depth;
                        let callee_node = node.child_by_field_name("function");
                        let args_node = node.child_by_field_name("arguments");
                        if let (Some(callee_n), Some(args_n)) = (callee_node, args_node) {
                            let callee_raw =
                                text_of(source, callee_n.start_byte(), callee_n.end_byte()).trim();
                            let callee_norm = callee_raw.replace(['\n', '\t', ' '], "");
                            let normalized_callee = if let Some(rest) = callee_norm
                                .strip_prefix("self.")
                                .or_else(|| callee_norm.strip_prefix("cls."))
                                .or_else(|| callee_norm.strip_prefix("this."))
                            {
                                if let Some(cls) = &frame.class_prefix {
                                    format!("{cls}.{rest}")
                                } else {
                                    rest.to_owned()
                                }
                            } else {
                                callee_norm.clone()
                            };
                            let method = callee_norm
                                .rsplit('.')
                                .next()
                                .unwrap_or(&callee_norm)
                                .rsplit("::")
                                .next()
                                .unwrap_or(&callee_norm);
                            let recv = callee_norm.rsplit_once('.').map(|(r, _)| r).unwrap_or("");
                            let entry = out.entry(frame.id).or_default();
                            if !entry.calls.contains(&normalized_callee) {
                                entry.calls.push(normalized_callee.clone());
                            }
                            if effective_depth > 0 {
                                entry.loop_calls.push(LoopCall {
                                    callee: normalized_callee.clone(),
                                    span: Interval(start as u64, end as u64),
                                    loop_depth: effective_depth,
                                });
                            }
                            if !is_batched_method(method) {
                                let arg_idx = usize::from(
                                    matches!(
                                        method,
                                        "QueryContext" | "QueryRowContext" | "ExecContext"
                                    ) && args_n.named_child_count() >= 2,
                                );
                                let sql_node = args_n.named_child(arg_idx).map(|mut a| {
                                    if a.child_by_field_name("function").is_some_and(|c| {
                                        text_of(source, c.start_byte(), c.end_byte()).trim()
                                            == "text"
                                    }) {
                                        if let Some(inner) = a
                                            .child_by_field_name("arguments")
                                            .and_then(|al| al.named_child(0))
                                        {
                                            a = inner;
                                        }
                                    }
                                    a
                                });
                                let sql_arg = sql_node.and_then(|a| {
                                    extract_sql_arg_from_slice(
                                        source,
                                        a.kind(),
                                        a.start_byte(),
                                        a.end_byte(),
                                    )
                                });
                                let rule_a = is_sql_method_rule_a(method)
                                    && sql_arg
                                        .as_ref()
                                        .is_some_and(|arg| starts_with_sql_verb(arg.text()));
                                let rule_b = !rule_a
                                    && (has_db_imp || frame.has_db_param)
                                    && !recv.is_empty()
                                    && (is_db_receiver_leaf(recv) || has_db_receiver_segment(recv))
                                    && is_sql_method_rule_b(method);
                                if rule_a || rule_b {
                                    let in_loop = effective_depth > 0;
                                    let raw_args =
                                        text_of(source, args_n.start_byte(), args_n.end_byte());
                                    let mut vars = BTreeSet::new();
                                    extract_arg_vars(raw_args, &mut vars);
                                    let invariant = in_loop
                                        && !frame
                                            .loop_vars
                                            .iter()
                                            .take(effective_depth as usize)
                                            .any(|lv| vars.iter().any(|v| lv.contains(v)));
                                    let (unpaginated, sql_finding) = match &sql_arg {
                                        Some(SqlArg::Static(sql)) if !is_aggregate_query(sql) => {
                                            let unpag =
                                                classify_query(sql, dialect, &empty_schema, false)
                                                    .ok()
                                                    .is_some_and(|(_, fs)| {
                                                        fs.iter().any(|f| {
                                                    f.kind == SqlFindingKind::UnpaginatedRead
                                                })
                                                    });
                                            (unpag, unpag.then(|| "UnpaginatedRead".to_owned()))
                                        }
                                        _ => (false, None),
                                    };
                                    entry.direct.push(IoSite {
                                        span: Interval(start as u64, end as u64),
                                        kind: IoKind::Db,
                                        in_loop,
                                        loop_depth: effective_depth,
                                        demonstrated: rule_a,
                                        invariant,
                                        unpaginated,
                                        label: normalized_callee.clone(),
                                        sql_finding,
                                    });
                                } else if is_http_call(&callee_norm, language) {
                                    entry.direct.push(IoSite {
                                        span: Interval(start as u64, end as u64),
                                        kind: IoKind::Http,
                                        in_loop: effective_depth > 0,
                                        loop_depth: effective_depth,
                                        demonstrated: false,
                                        invariant: false,
                                        unpaginated: false,
                                        label: normalized_callee,
                                        sql_finding: None,
                                    });
                                }
                            }
                        }
                    }
                }

                for i in (0..node.child_count()).rev() {
                    if let Some(child) = node.child(i) {
                        stack.push(Event::Enter(child));
                    }
                }
            }
        }
    }
    out
}

/// Resolve a callee name in `caller_path` to a corpus function id using
/// same-file names, class prefixes, or cross-file `import_bindings`.
fn resolve_callee<'a>(
    corpus: &'a Corpus,
    caller_path: &str,
    callee: &str,
    by_path_name: &BTreeMap<(&'a str, &'a str), &'a str>,
) -> Option<&'a str> {
    if let Some(&id) = by_path_name.get(&(caller_path, callee)) {
        return Some(id);
    }
    let file = corpus.files.get(caller_path)?;
    // Direct imported symbol: `campaign_metrics(...)`.
    if let Some(binding) = file.import_bindings.get(callee) {
        for cand in module_paths(caller_path, &binding.module) {
            if let Some(&id) = by_path_name.get(&(cand.as_str(), binding.symbol.as_str())) {
                return Some(id);
            }
        }
        // TS/JS/Go/Rust fallback path matching.
        if let Some(id) = find_imported_fn(
            &binding.module,
            &binding.symbol,
            caller_path,
            corpus,
            by_path_name,
        ) {
            return Some(id);
        }
    }
    // Qualified imported call: `mod.helper(...)`.
    if let Some((prefix, member)) = callee.split_once('.') {
        if let Some(binding) = file.import_bindings.get(prefix) {
            let full_mod = if binding.symbol == "*" || binding.symbol == "default" {
                binding.module.clone()
            } else {
                format!("{}.{}", binding.module, binding.symbol)
            };
            for cand in module_paths(caller_path, &full_mod) {
                if let Some(&id) = by_path_name.get(&(cand.as_str(), member)) {
                    return Some(id);
                }
            }
            if let Some(id) = find_imported_fn(&full_mod, member, caller_path, corpus, by_path_name)
            {
                return Some(id);
            }
        }
    }
    None
}

fn find_imported_fn<'a>(
    module: &str,
    symbol: &str,
    caller_path: &str,
    corpus: &'a Corpus,
    by_path_name: &BTreeMap<(&'a str, &'a str), &'a str>,
) -> Option<&'a str> {
    let dir = caller_path.rsplit_once('/').map_or("", |(d, _)| d);
    let cleaned = module
        .trim_start_matches("./")
        .replace("::", "/")
        .replace('.', "/");
    for ext in ["py", "ts", "tsx", "js", "jsx", "go", "rs"] {
        let rel = if module.starts_with('.') && !dir.is_empty() {
            format!("{dir}/{cleaned}.{ext}")
        } else {
            format!("{cleaned}.{ext}")
        };
        if corpus.files.contains_key(&rel) {
            if let Some(&id) = by_path_name.get(&(rel.as_str(), symbol)) {
                return Some(id);
            }
        }
    }
    None
}

/// Compute corpus-wide direct and interprocedural (up to 3 hops) DB/HTTP N+1
/// and invariant-I/O findings for `scope`, using the full `corpus` call graph.
pub(crate) fn repo_io_findings(corpus: &Corpus, scope: &Scope) -> Vec<(String, CostFinding)> {
    let mut by_path_name: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    let mut fn_by_id: BTreeMap<&str, (&str, &crate::index::Function)> = BTreeMap::new();
    for (path, file) in corpus.files.iter() {
        for f in &file.functions {
            by_path_name
                .entry((path.as_str(), f.name.as_str()))
                .or_insert(f.id.as_str());
            fn_by_id.insert(f.id.as_str(), (path.as_str(), f));
        }
    }

    // Build transitive DB/HTTP reachability (shortest chain, max 3 hops).
    #[derive(Clone)]
    struct Reach {
        demonstrated: bool,
        hops: usize,
        chain: Vec<String>,
    }

    let mut reach: BTreeMap<(&str, IoKind), Reach> = BTreeMap::new();
    for (&fn_id, &(_path, f)) in &fn_by_id {
        for site in &f.io.direct {
            let key = (fn_id, site.kind);
            let entry = reach.entry(key).or_insert_with(|| Reach {
                demonstrated: site.demonstrated,
                hops: 0,
                chain: vec![f.name.clone()],
            });
            if site.demonstrated {
                entry.demonstrated = true;
            }
        }
    }

    // Monotone fixpoint up to 3 hops.
    for _hop in 0..3 {
        let mut updates = Vec::new();
        for (&fn_id, &(path, f)) in &fn_by_id {
            for callee_name in &f.io.calls {
                let Some(target_id) = resolve_callee(corpus, path, callee_name, &by_path_name)
                else {
                    continue;
                };
                if target_id == fn_id {
                    continue;
                }
                for kind in [IoKind::Db, IoKind::Http] {
                    if let Some(target_reach) = reach.get(&(target_id, kind)) {
                        if target_reach.hops >= 3 {
                            continue;
                        }
                        if target_reach.chain.iter().any(|n| n == &f.name) {
                            continue;
                        }
                        let new_hops = target_reach.hops + 1;
                        let replace = match reach.get(&(fn_id, kind)) {
                            None => true,
                            Some(cur) => {
                                (target_reach.demonstrated && !cur.demonstrated)
                                    || (target_reach.demonstrated == cur.demonstrated
                                        && new_hops < cur.hops)
                            }
                        };
                        if replace {
                            let mut chain = vec![f.name.clone()];
                            chain.extend(target_reach.chain.iter().cloned());
                            updates.push((
                                (fn_id, kind),
                                Reach {
                                    demonstrated: target_reach.demonstrated,
                                    hops: new_hops,
                                    chain,
                                },
                            ));
                        }
                    }
                }
            }
        }
        if updates.is_empty() {
            break;
        }
        for (k, v) in updates {
            reach.insert(k, v);
        }
    }

    let mut findings = Vec::new();
    let mut seen: BTreeSet<(String, u64, u64, String)> = BTreeSet::new();

    for (path, file) in corpus.scoped(scope) {
        for f in &file.functions {
            if !crate::index::matches_scope(scope, path, f) {
                continue;
            }
            for site in &f.io.direct {
                if !site.in_loop {
                    continue;
                }
                let (rule, before, after, severity, demonstrated, recommendation) = match site.kind
                {
                    IoKind::Db if site.invariant => (
                        "cost.repeated_invariant_io",
                        if site.loop_depth >= 2 {
                            "O(N*M) DB roundtrips"
                        } else {
                            "O(N) DB roundtrips"
                        },
                        "O(1) hoisted DB query",
                        if site.loop_depth >= 2 { 0.96 } else { 0.93 },
                        site.demonstrated,
                        "Hoist the invariant SQL query out of the loop and reuse its result.",
                    ),
                    IoKind::Db => (
                        "cost.n_plus_one_db",
                        if site.loop_depth >= 2 {
                            "O(N*M) DB roundtrips"
                        } else {
                            "O(N) DB roundtrips"
                        },
                        "O(1) batched/JOIN DB query",
                        if site.loop_depth >= 2 { 0.98 } else { 0.95 },
                        site.demonstrated,
                        "Batch the query outside the loop using JOIN, GROUP BY, or WHERE id IN (...).",
                    ),
                    IoKind::Http => (
                        "cost.n_plus_one_http",
                        if site.loop_depth >= 2 {
                            "O(N*M) HTTP roundtrips"
                        } else {
                            "O(N) HTTP roundtrips"
                        },
                        "O(1) batched/concurrent HTTP",
                        if site.loop_depth >= 2 { 0.85 } else { 0.78 },
                        false,
                        "Batch or parallelize outbound HTTP requests outside the loop.",
                    ),
                };
                let dedup = (path.to_owned(), site.span.0, site.span.1, rule.to_owned());
                if !seen.insert(dedup) {
                    continue;
                }
                let mut assumptions = Vec::new();
                if let Some(sf) = &site.sql_finding {
                    assumptions.push(sf.clone());
                }
                if !demonstrated {
                    assumptions.push("driver_call_without_inline_sql".into());
                }
                findings.push((
                    path.to_owned(),
                    CostFinding {
                        rule: rule.into(),
                        name: f.name.clone(),
                        span: site.span.clone(),
                        before: before.into(),
                        after: after.into(),
                        assumptions,
                        demonstrated,
                        severity,
                        chain: vec![f.name.clone()],
                        recommendation: Some(recommendation.into()),
                        label: Some(site.label.clone()),
                    },
                ));
            }

            // Interprocedural calls in loops reaching a DB/HTTP helper.
            for call in &f.io.loop_calls {
                let Some(target_id) = resolve_callee(corpus, path, &call.callee, &by_path_name)
                else {
                    continue;
                };
                for kind in [IoKind::Db, IoKind::Http] {
                    let Some(target_reach) = reach.get(&(target_id, kind)) else {
                        continue;
                    };
                    if target_reach.hops > 2 && kind == IoKind::Db && target_reach.demonstrated {
                        // Keep >2-hop transitive findings heuristic rather than P4.
                    }
                    let (rule, before, after, severity, demonstrated, recommendation) = match kind {
                        IoKind::Db => (
                            "cost.n_plus_one_db",
                            if call.loop_depth >= 2 {
                                "O(N*M) DB roundtrips"
                            } else {
                                "O(N) DB roundtrips"
                            },
                            "O(1) batched/JOIN DB query",
                            if call.loop_depth >= 2 { 0.97 } else { 0.94 },
                            target_reach.demonstrated && target_reach.hops <= 2,
                            "Batch the database query outside the loop instead of calling a DB-backed helper per iteration.",
                        ),
                        IoKind::Http => (
                            "cost.n_plus_one_http",
                            if call.loop_depth >= 2 {
                                "O(N*M) HTTP roundtrips"
                            } else {
                                "O(N) HTTP roundtrips"
                            },
                            "O(1) batched/concurrent HTTP",
                            0.76,
                            false,
                            "Batch or parallelize the HTTP-backed helper call outside the loop.",
                        ),
                    };
                    let dedup = (path.to_owned(), call.span.0, call.span.1, rule.to_owned());
                    if !seen.insert(dedup) {
                        continue;
                    }
                    let mut chain = vec![f.name.clone()];
                    chain.extend(target_reach.chain.iter().cloned());
                    let assumptions = if demonstrated {
                        vec!["interprocedural_db_call".into()]
                    } else {
                        vec![
                            "interprocedural_db_call".into(),
                            "driver_call_without_inline_sql".into(),
                        ]
                    };
                    findings.push((
                        path.to_owned(),
                        CostFinding {
                            rule: rule.into(),
                            name: f.name.clone(),
                            span: call.span.clone(),
                            before: before.into(),
                            after: after.into(),
                            assumptions,
                            demonstrated,
                            severity,
                            chain,
                            recommendation: Some(recommendation.into()),
                            label: Some(call.callee.clone()),
                        },
                    ));
                }
            }
        }
    }
    findings
}
