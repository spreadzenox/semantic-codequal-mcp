use sci_cost::v3::Bound;
use sci_ir::Span;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TableId {
    pub namespace: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Index {
    pub keys: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    pub predicate: Option<String>,
    pub origin: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Table {
    pub columns: BTreeSet<String>,
    pub indexes: Vec<Index>,
    pub rows: Bound,
    pub width: Bound,
    pub complete: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Schema(pub BTreeMap<TableId, Table>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dialect {
    Generic,
    PostgreSql,
    SQLite,
    MySql,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlError {
    Parse(String),
    Unsupported,
    Budget,
}

impl std::fmt::Display for SqlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(msg) => write!(f, "SQL parse error: {msg}"),
            Self::Unsupported => f.write_str("unsupported SQL or ORM construct"),
            Self::Budget => f.write_str("SQL analysis budget exceeded"),
        }
    }
}

impl std::error::Error for SqlError {}

use sqlparser::{
    ast::*,
    dialect,
    parser::Parser,
    tokenizer::{Token, Tokenizer},
};

impl Dialect {
    pub(crate) fn parser(self) -> &'static dyn dialect::Dialect {
        match self {
            Self::Generic => &dialect::GenericDialect,
            Self::PostgreSql => &dialect::PostgreSqlDialect {},
            Self::SQLite => &dialect::SQLiteDialect {},
            Self::MySql => &dialect::MySqlDialect {},
        }
    }
    pub(crate) fn parse(self, text: &str) -> Result<Vec<Statement>, SqlError> {
        if text.len() > 262144 {
            return Err(SqlError::Budget);
        }
        let tokens = Tokenizer::new(self.parser(), text)
            .tokenize()
            .map_err(|e| SqlError::Parse(e.to_string()))?;
        let (mut depth, mut count, mut chain) = (0usize, 0, 0);
        for t in &tokens {
            match t {
                Token::LParen | Token::LBracket => depth += 1,
                Token::RParen | Token::RBracket => depth = depth.saturating_sub(1),
                Token::SemiColon => {
                    count = 0;
                    chain = 0;
                }
                Token::Comma => chain = 0,
                // Also bound left-associative expression chains. The parser's
                // recursion guard alone does not bound the resulting AST height.
                Token::Word(_) | Token::Number(..) => chain += 1,
                Token::Whitespace(_) => continue,
                _ => {}
            }
            count += 1;
            if depth > 32 || count > 2048 || chain > 192 {
                return Err(SqlError::Budget);
            }
        }
        Parser::new(self.parser())
            .with_recursion_limit(48)
            .with_tokens(tokens)
            .parse_statements()
            .map_err(|e| SqlError::Parse(e.to_string()))
    }
}

pub(crate) fn ident(i: &Ident) -> String {
    if i.quote_style.is_some() {
        i.value.clone()
    } else {
        i.value.to_ascii_lowercase()
    }
}
pub(crate) fn table_id(n: &ObjectName) -> Result<TableId, SqlError> {
    let mut parts =
        n.0.iter()
            .map(|p| p.as_ident().map(ident).ok_or(SqlError::Unsupported))
            .collect::<Result<Vec<_>, _>>()?;
    let name = parts.pop().ok_or(SqlError::Unsupported)?;
    Ok(TableId {
        namespace: parts.join("."),
        name,
    })
}
impl Table {
    pub(crate) fn new(id: &TableId, complete: bool) -> Self {
        let label = if id.namespace.is_empty() {
            id.name.clone()
        } else {
            format!("{}.{}", id.namespace, id.name)
        };
        Self {
            columns: BTreeSet::new(),
            indexes: Vec::new(),
            rows: crate::estimate::size(format!("rows({label})")),
            width: crate::estimate::size(format!("width({label})")),
            complete,
        }
    }
    pub(crate) fn add(&mut self, keys: Vec<String>, unique: bool, primary: bool, origin: Span) {
        if keys.is_empty()
            || keys.iter().any(|k| !self.columns.contains(k))
            || primary && self.indexes.iter().any(|i| i.primary)
        {
            self.complete = false;
            return;
        }
        self.indexes.push(Index {
            keys,
            unique: unique || primary,
            primary,
            predicate: None,
            origin,
        });
    }
}

pub(crate) fn key(e: &Expr, resolve: &impl Fn(&[Ident]) -> Option<String>) -> Option<String> {
    match e {
        Expr::Identifier(i) => resolve(std::slice::from_ref(i)),
        Expr::CompoundIdentifier(ids) => resolve(ids),
        Expr::Nested(inner) => key(inner, resolve),
        Expr::Collate { expr, collation } => {
            Some(format!("{} COLLATE {}", key(expr, resolve)?, collation))
        }
        Expr::Function(f) => {
            let FunctionArguments::List(args) = &f.args else {
                return None;
            };
            if !args.clauses.is_empty()
                || args.duplicate_treatment.is_some()
                || f.over.is_some()
                || f.filter.is_some()
            {
                return None;
            }
            let args = args
                .args
                .iter()
                .map(|arg| match arg {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => key(e, resolve),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            let name = f
                .name
                .0
                .iter()
                .map(|n| n.as_ident().map(ident))
                .collect::<Option<Vec<_>>>()?;
            Some(format!("{}({})", name.join("."), args.join(", ")))
        }
        Expr::BinaryOp { left, op, right } => Some(format!(
            "({} {} {})",
            key(left, resolve)?,
            op,
            key(right, resolve)?
        )),
        Expr::Value(v) => Some(v.to_string()),
        _ => None,
    }
}
