use crate::{
    estimate::{number, Join},
    plan::{enumerate, Finish},
    schema::{ident, key, table_id},
    Access, Dialect, Op, Plan, Schema, SqlError, Table, TableId,
};
use sqlparser::ast::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fact {
    pub key: String,
    pub op: String,
    value: String,
    pub needs: usize,
}

impl Fact {
    pub fn implies(&self, required: &Self) -> bool {
        if self == required {
            return true;
        }
        if self.key != required.key {
            return false;
        }
        if required.op == "IS NOT NULL" {
            return matches!(
                self.op.as_str(),
                "=" | "<" | ">" | "<=" | ">=" | "TRUE" | "IS NOT NULL"
            );
        }
        if self.needs != 0 {
            return false;
        }
        let (Ok(x), Ok(y)) = (self.value.parse::<i128>(), required.value.parse::<i128>()) else {
            return false;
        };
        match (self.op.as_str(), required.op.as_str()) {
            ("=" | ">" | ">=", ">=") => x >= y,
            ("=" | "<" | "<=", "<=") => x <= y,
            (">", ">") => x >= y,
            ("<", "<") => x <= y,
            ("=" | ">=", ">") => x > y,
            ("=" | "<=", "<") => x < y,
            _ => false,
        }
    }
}

pub(crate) struct Relation {
    pub id: TableId,
    pub table: Table,
    pub unknown: bool,
    pub kind: Join,
    pub branches: Vec<Vec<Fact>>,
    pub partial: Vec<Option<Vec<Fact>>>,
    pub order: Vec<String>,
    alias: String,
    columns: BTreeMap<String, String>,
    filtered: bool,
}

fn bare(mut e: &Expr) -> &Expr {
    while let Expr::Nested(inner) = e {
        e = inner
    }
    e
}
fn owner(ids: &[Ident], rels: &[Relation]) -> Option<(usize, String)> {
    let col = ident(ids.last()?);
    let mut matches = rels.iter().enumerate().filter(|(_, r)| {
        (ids.len() == 1 || ident(&ids[ids.len() - 2]) == r.alias)
            && (ids.len() < 3 || ident(&ids[ids.len() - 3]) == r.id.namespace)
            && (r.columns.contains_key(&col) || r.unknown)
    });
    let (idx, r) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some((idx, r.columns.get(&col)?.clone()))
}
fn resolved(e: &Expr, rels: &[Relation]) -> Option<(usize, String)> {
    let idx = std::cell::Cell::new(None);
    let s = key(e, &|ids| {
        let (i, k) = owner(ids, rels)?;
        if idx.replace(Some(i)).is_some_and(|prev| prev != i) {
            return None;
        }
        Some(k)
    })?;
    Some((idx.get()?, s))
}

fn fact(e: &Expr, rels: &[Relation], target: usize) -> Option<Fact> {
    let make = |lhs: &Expr, op: &str, rhs: Option<&Expr>| {
        let (idx, key) = resolved(lhs, rels)?;
        if idx != target {
            return None;
        }
        let (value, needs) = match rhs.map(bare) {
            None => (String::new(), 0),
            Some(Expr::Value(v)) if !matches!(v.value, Value::Null) => (v.to_string(), 0),
            Some(e) => {
                let (other, col) = resolved(e, rels)?;
                if other == idx {
                    return None;
                }
                (col, 1usize << other)
            }
        };
        Some(Fact {
            key,
            op: op.into(),
            value,
            needs,
        })
    };
    match bare(e) {
        Expr::BinaryOp { left, op, right } => {
            let reverse = match op {
                BinaryOperator::Eq => "=",
                BinaryOperator::Lt => ">",
                BinaryOperator::Gt => "<",
                BinaryOperator::GtEq => "<=",
                BinaryOperator::LtEq => ">=",
                _ => return None,
            };
            make(left, &op.to_string(), Some(right)).or_else(|| make(right, reverse, Some(left)))
        }
        Expr::IsNull(e) => make(e, "IS NULL", None),
        Expr::IsNotNull(e) => make(e, "IS NOT NULL", None),
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) => make(bare(e), "TRUE", None),
        _ => None,
    }
}

type Arms = Vec<Vec<Fact>>;
fn and(a: Arms, b: Arms) -> Result<Arms, SqlError> {
    if a.len() * b.len() > 32 {
        return Err(SqlError::Budget);
    }
    let mut arms = vec![];
    for x in &a {
        for y in &b {
            if x.len() + y.len() > 128 {
                return Err(SqlError::Budget);
            }
            arms.push(x.iter().chain(y).cloned().collect())
        }
    }
    Ok(arms)
}
fn predicates(e: &Expr, rels: &[Relation], target: usize, strict: bool) -> Result<Arms, SqlError> {
    match bare(e) {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => and(
            predicates(left, rels, target, strict)?,
            predicates(right, rels, target, strict)?,
        ),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Or,
            right,
        } if !strict => {
            let mut a = predicates(left, rels, target, false)?;
            a.extend(predicates(right, rels, target, false)?);
            if a.len() > 32 {
                return Err(SqlError::Budget);
            }
            Ok(a)
        }
        Expr::Between {
            expr,
            negated: false,
            low,
            high,
        } if !strict => {
            let e = Expr::BinaryOp {
                left: expr.clone(),
                op: BinaryOperator::GtEq,
                right: low.clone(),
            };
            let f = Expr::BinaryOp {
                left: expr.clone(),
                op: BinaryOperator::LtEq,
                right: high.clone(),
            };
            and(
                predicates(&e, rels, target, false)?,
                predicates(&f, rels, target, false)?,
            )
        }
        _ => {
            let f = fact(e, rels, target);
            if strict && f.as_ref().is_none_or(|f| f.needs != 0) {
                return Err(SqlError::Unsupported);
            }
            Ok(vec![f.into_iter().collect()])
        }
    }
}

fn partial(text: &str, dialect: Dialect, r: &Relation) -> Option<Vec<Fact>> {
    let stmts = dialect
        .parse(&format!("SELECT * FROM t WHERE {text}"))
        .ok()?;
    let [Statement::Query(q)] = stmts.as_slice() else {
        return None;
    };
    let SetExpr::Select(s) = q.body.as_ref() else {
        return None;
    };
    predicates(s.selection.as_ref()?, std::slice::from_ref(r), 0, true)
        .ok()?
        .pop()
        .filter(|facts| {
            facts
                .iter()
                .all(|f| !f.value.starts_with(['$', '?', ':', '@']))
        })
}
fn projection(
    items: &[SelectItem],
    r: &Relation,
    names: &[TableAliasColumnDef],
) -> Result<BTreeMap<String, String>, SqlError> {
    let mut map = BTreeMap::new();
    if names.len() > items.len() {
        return Err(SqlError::Unsupported);
    }
    for (pos, item) in items.iter().enumerate() {
        let (expr, alias) = match item {
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..) => {
                if !names.is_empty() {
                    return Err(SqlError::Unsupported);
                }
                map.extend(r.columns.clone());
                continue;
            }
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(ident(alias))),
            SelectItem::UnnamedExpr(e) => (e, None),
        };
        let (_, col) = resolved(expr, std::slice::from_ref(r)).ok_or(SqlError::Unsupported)?;
        if map
            .insert(
                names
                    .get(pos)
                    .map(|n| ident(&n.name))
                    .or(alias)
                    .unwrap_or_else(|| col.clone()),
                col,
            )
            .is_some()
        {
            return Err(SqlError::Unsupported);
        }
    }
    Ok(map)
}

type Ctes<'a> = BTreeMap<String, &'a Cte>;
struct Resolver<'a> {
    schema: &'a Schema,
    dialect: Dialect,
}
impl Resolver<'_> {
    fn relation(&self, f: &TableFactor, ctes: &Ctes, depth: usize) -> Result<Relation, SqlError> {
        if depth > 12 {
            return Err(SqlError::Budget);
        }
        let (id, sub, alias) = match f {
            TableFactor::Table {
                name,
                alias,
                args: None,
                ..
            } => {
                let id = table_id(name)?;
                let sub = if id.namespace.is_empty() {
                    ctes.get(&id.name).map(|c| c.query.as_ref())
                } else {
                    None
                };
                (id, sub, alias)
            }
            TableFactor::Derived {
                lateral: false,
                subquery,
                alias,
            } => (
                TableId {
                    namespace: String::new(),
                    name: String::new(),
                },
                Some(subquery.as_ref()),
                alias,
            ),
            _ => return Err(SqlError::Unsupported),
        };
        if alias.as_ref().is_some_and(|a| !a.columns.is_empty()) {
            return Err(SqlError::Unsupported);
        }
        let alias = alias
            .as_ref()
            .map(|a| ident(&a.name))
            .unwrap_or_else(|| id.name.clone());
        if let Some(q) = sub {
            // Only transparent projections and filters can be safely flattened.
            let SetExpr::Select(s) = q.body.as_ref() else {
                return Err(SqlError::Unsupported);
            };
            if q.with.is_some()
                || q.limit_clause.is_some()
                || q.order_by.is_some()
                || q.fetch.is_some()
                || s.distinct.is_some()
                || s.top.is_some()
                || s.having.is_some()
                || aggregate(s)
                || grouped(s)
                || s.from.len() != 1
                || !s.from[0].joins.is_empty()
            {
                return Err(SqlError::Unsupported);
            }
            let mut r = self.relation(&s.from[0].relation, ctes, depth + 1)?;
            if let Some(e) = &s.selection {
                let facts = predicates(e, std::slice::from_ref(&r), 0, false)?;
                r.branches = and(r.branches, facts)?;
                r.filtered = true;
            }
            let names = ctes
                .get(&id.name)
                .map_or(&[][..], |c| c.alias.columns.as_slice());
            r.columns = projection(&s.projection, &r, names)?;
            r.alias = alias;
            return Ok(r);
        }
        let t = self.schema.0.get(&id);
        if t.is_some_and(|t| t.indexes.len() > 256 || t.columns.len() > 4096) {
            return Err(SqlError::Budget);
        }
        let table = t.cloned().unwrap_or_else(|| Table::new(&id, false));
        let columns = table
            .columns
            .iter()
            .map(|c| (c.clone(), c.clone()))
            .collect();
        let mut r = Relation {
            id,
            alias,
            table,
            columns,
            kind: Join::Inner,
            unknown: t.is_none(),
            branches: vec![vec![]],
            partial: vec![],
            order: vec![],
            filtered: false,
        };
        r.partial = r
            .table
            .indexes
            .iter()
            .map(|i| {
                i.predicate
                    .as_ref()
                    .and_then(|p| partial(p, self.dialect, &r))
            })
            .collect();
        Ok(r)
    }
}
fn outer_mixed(from: &[TableWithJoins], rels: &[Relation]) -> bool {
    from.len() > 1 && rels.iter().any(|r| r.kind != Join::Inner)
}
fn grouped(s: &Select) -> bool {
    !matches!(&s.group_by,GroupByExpr::Expressions(v,_) if v.is_empty())
}
fn aggregate(s: &Select) -> bool {
    s.projection.iter().any(|item| {
        let expr = match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => e,
            _ => return false,
        };
        let Expr::Function(f) = expr else {
            return false;
        };
        let name = f.name.to_string().to_ascii_lowercase();
        f.over.is_none() && matches!(name.as_str(), "count" | "sum" | "avg" | "min" | "max")
    })
}
fn cap(e: &Expr) -> Option<u64> {
    if let Expr::Value(v) = e {
        if let Value::Number(n, _) = &v.value {
            return n.parse().ok();
        }
    }
    None
}

pub fn analyze(query: &str, dialect: Dialect, schema: &Schema) -> Result<Vec<Plan>, SqlError> {
    Ok(run(query, dialect, schema)?.plans)
}

// Scalar and correlated subqueries cannot be treated as free predicate work.
// Allow SELECT inside a derived table or a CTE, which relation() resolves.
fn validate_context(query: &str, dialect: Dialect) -> Result<(), SqlError> {
    use sqlparser::{
        keywords::Keyword,
        tokenizer::{Token, Tokenizer},
    };
    let tokens = Tokenizer::new(dialect.parser(), query)
        .tokenize()
        .map_err(|e| SqlError::Parse(e.to_string()))?;
    let mut previous: Option<&Token> = None;
    let mut before: Option<&Token> = None;
    for t in tokens.iter().filter(|t| !matches!(t, Token::Whitespace(_))) {
        if matches!(t,Token::Word(w) if matches!(w.keyword, Keyword::SELECT|Keyword::WITH))
            && matches!(previous, Some(Token::LParen))
            && !matches!(before,Some(Token::Word(w)) if matches!(w.keyword,Keyword::AS|Keyword::FROM|Keyword::JOIN))
        {
            return Err(SqlError::Unsupported);
        }
        before = previous;
        previous = Some(t);
    }
    Ok(())
}

struct Analysis {
    plans: Vec<Plan>,
    select: bool,
    limited: bool,
    consumes: bool,
}

fn run(query: &str, dialect: Dialect, schema: &Schema) -> Result<Analysis, SqlError> {
    if query.contains("${") || query.contains("{{") || query.contains("%s") {
        return Err(SqlError::Unsupported);
    }
    let stmts = dialect.parse(query)?;
    validate_context(query, dialect)?;
    let [stmt] = stmts.as_slice() else {
        return Err(SqlError::Unsupported);
    };
    let resolver = Resolver { schema, dialect };
    let mut ctes = Ctes::new();
    let mut order = &[][..];
    let mut limit = None;
    let mut offset = false;
    let mut select = None;
    let (from, selection) = match stmt {
        Statement::Query(q) => {
            if q.fetch.is_some() || !q.pipe_operators.is_empty() {
                return Err(SqlError::Unsupported);
            }
            if let Some(with) = &q.with {
                if with.recursive {
                    return Err(SqlError::Unsupported);
                }
                for c in &with.cte_tables {
                    if matches!(c.materialized, Some(CteAsMaterialized::Materialized))
                        || !matches!(c.query.body.as_ref(), SetExpr::Select(_))
                    {
                        return Err(SqlError::Unsupported);
                    }
                    ctes.insert(ident(&c.alias.name), c);
                }
            }
            let SetExpr::Select(s) = q.body.as_ref() else {
                return Err(SqlError::Unsupported);
            };
            if s.top.is_some() || s.into.is_some() {
                return Err(SqlError::Unsupported);
            }
            select = Some(s.as_ref());
            if let Some(o) = &q.order_by {
                let OrderByKind::Expressions(v) = &o.kind else {
                    return Err(SqlError::Unsupported);
                };
                order = v;
            }
            match &q.limit_clause {
                Some(LimitClause::LimitOffset {
                    limit: l,
                    offset: o,
                    ..
                }) => {
                    limit = l.as_ref();
                    offset = o.is_some()
                }
                Some(LimitClause::OffsetCommaLimit { limit: l, .. }) => {
                    limit = Some(l);
                    offset = true
                }
                None => {}
            }
            (s.from.as_slice(), s.selection.as_ref())
        }
        Statement::Update {
            table,
            selection,
            from: None,
            ..
        } => (std::slice::from_ref(table), selection.as_ref()),
        Statement::Delete(d) if d.using.is_none() => {
            let (FromTable::WithFromKeyword(v) | FromTable::WithoutKeyword(v)) = &d.from;
            order = &d.order_by;
            limit = d.limit.as_ref();
            (v.as_slice(), d.selection.as_ref())
        }
        _ => return Err(SqlError::Unsupported),
    };
    if from.iter().map(|t| 1 + t.joins.len()).sum::<usize>() > 24 {
        return Err(SqlError::Budget);
    }
    let mut rels = vec![];
    let mut joins = vec![];
    for t in from {
        rels.push(resolver.relation(&t.relation, &ctes, 0)?);
        for j in &t.joins {
            use JoinOperator::*;
            let (kind, constraint) = match &j.join_operator {
                Inner(c) | Join(c) => (crate::estimate::Join::Inner, Some(c)),
                Left(c) | LeftOuter(c) => (crate::estimate::Join::Left, Some(c)),
                Right(c) | RightOuter(c) => (crate::estimate::Join::Right, Some(c)),
                FullOuter(c) => (crate::estimate::Join::Full, Some(c)),
                CrossJoin => (crate::estimate::Join::Inner, None),
                _ => return Err(SqlError::Unsupported),
            };
            let mut r = resolver.relation(&j.relation, &ctes, 0)?;
            r.kind = kind;
            if let Some(JoinConstraint::On(e)) = constraint {
                joins.push((rels.len(), e))
            }
            rels.push(r)
        }
    }
    if outer_mixed(from, &rels) {
        return Err(SqlError::Unsupported);
    }
    if rels.iter().map(|r| r.table.indexes.len()).sum::<usize>() > 256 {
        return Err(SqlError::Budget);
    }
    let outer = rels.iter().any(|r| r.kind != Join::Inner);
    for i in 0..rels.len() {
        let mut facts = std::mem::take(&mut rels[i].branches);
        if !outer {
            if let Some(e) = selection {
                facts = and(facts, predicates(e, &rels, i, false)?)?
            }
        }
        for &(pos, e) in &joins {
            // For outer joins only ON can constrain the nullable input of a
            // left join. No WHERE predicates cross a null-extension boundary.
            if !outer || i == pos && matches!(rels[pos].kind, Join::Inner | Join::Left) {
                facts = and(facts, predicates(e, &rels[..=pos], i, false)?)?
            }
        }
        rels[i].branches = facts;
    }
    if rels.len() == 1 {
        let mut keys = vec![];
        for o in order {
            if o.options.nulls_first.is_some() {
                keys.clear();
                break;
            }
            let mut e = &o.expr;
            if let (Some(s), Expr::Identifier(n)) = (select, e) {
                for item in &s.projection {
                    if let SelectItem::ExprWithAlias { expr, alias } = item {
                        if ident(n) == ident(alias) {
                            e = expr
                        }
                    }
                }
            }
            let Some((_, mut k)) = resolved(e, &rels) else {
                keys.clear();
                break;
            };
            if o.options.asc == Some(false) {
                k.push_str(" DESC")
            }
            keys.push(k)
        }
        rels[0].order = keys;
    }
    let scalar = select.is_some_and(|s| aggregate(s) && !grouped(s));
    let finish = Finish {
        unique: false,
        filter: selection.is_some() || !joins.is_empty() || rels.iter().any(|r| r.filtered),
        group: scalar || select.is_some_and(|s| grouped(s) || s.distinct.is_some()),
        scalar,
        sort: !order.is_empty(),
        limit: limit.is_some(),
        cap: limit.and_then(cap),
        offset,
    };
    // Do not claim forced consumption for constants, unresolved predicates,
    // contradictory equalities or aggregates with possible index shortcuts.
    let consumes = !scalar
        && !rels.iter().any(|r| r.filtered)
        && selection.is_none_or(|e| {
            predicates(e, &rels, 0, true).is_ok_and(|arms| {
                let mut seen = BTreeSet::new();
                arms.iter().flatten().all(|f| seen.insert(f.key.clone()))
            })
        });
    Ok(Analysis {
        plans: enumerate(&rels, finish)?,
        select: select.is_some(),
        limited: limit.is_some(),
        consumes,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SqlFindingKind {
    FullScanRequired,
    PossibleScan,
    UnpaginatedRead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlFinding {
    pub table: TableId,
    pub kind: SqlFindingKind,
}

fn reads(p: &Plan, scans: &mut BTreeSet<TableId>, seeks: &mut BTreeSet<TableId>) {
    match &p.op {
        Op::Read(id, Access::Seek { .. }) => {
            seeks.insert(id.clone());
        }
        Op::Read(id, _) => {
            scans.insert(id.clone());
        }
        _ => {}
    }
    for c in &p.inputs {
        reads(c, scans, seeks)
    }
}

/// Findings describe alternatives in the modeled profile, never an observed engine choice.
pub fn classify_query(
    sql: &str,
    dialect: Dialect,
    schema: &Schema,
    closed_profile: bool,
) -> Result<(Vec<Plan>, Vec<SqlFinding>), SqlError> {
    let Analysis {
        plans,
        select,
        limited,
        consumes,
    } = run(sql, dialect, schema)?;
    let mut scans = BTreeSet::new();
    let mut seeks = BTreeSet::new();
    for p in &plans {
        reads(p, &mut scans, &mut seeks)
    }
    let mut findings = vec![];
    let single = plans.iter().all(|p| p.read_count() == 1);
    let plural = plans
        .iter()
        .all(|p| p.rows != number(1) && p.rows != number(0));
    for id in scans {
        let required = closed_profile
            && consumes
            && single
            && !limited
            && !seeks.contains(&id)
            && schema.0.get(&id).is_some_and(|t| t.complete);
        findings.push(SqlFinding {
            table: id.clone(),
            kind: if required {
                SqlFindingKind::FullScanRequired
            } else {
                SqlFindingKind::PossibleScan
            },
        });
        if select && !limited && plural {
            findings.push(SqlFinding {
                table: id,
                kind: SqlFindingKind::UnpaginatedRead,
            })
        }
    }
    Ok((plans, findings))
}
