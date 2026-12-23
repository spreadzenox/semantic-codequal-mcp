use crate::{
    schema::{ident, key, table_id},
    Dialect, Index, Schema, SqlError, Table, TableId,
};
use sci_ir::Span;
use sqlparser::ast::*;
use std::collections::BTreeMap;

// Positions are scoped to a migration batch. The public snapshot has no index names.
type Names = BTreeMap<(TableId, String), usize>;
struct Migration {
    names: Names,
    span: Span,
}

impl Migration {
    fn record(
        &mut self,
        id: &TableId,
        t: &mut Table,
        name: Option<String>,
        i: Index,
        optional: bool,
    ) {
        if let Some(n) = name {
            let k = (id.clone(), n);
            if self.names.contains_key(&k) {
                if !optional {
                    t.complete = false
                }
                return;
            }
            self.names.insert(k, t.indexes.len());
        }
        if i.primary && t.indexes.iter().any(|x| x.primary) {
            t.complete = false
        }
        t.indexes.push(i)
    }
    fn column(&mut self, id: &TableId, t: &mut Table, c: ColumnDef, optional: bool) {
        let col = ident(&c.name);
        if !t.columns.insert(col.clone()) {
            if !optional {
                t.complete = false
            }
            return;
        }
        for o in c.options {
            match o.option {
                ColumnOption::Unique { is_primary, .. } => self.record(
                    id,
                    t,
                    o.name.as_ref().map(ident),
                    Index {
                        keys: vec![col.clone()],
                        primary: is_primary,
                        unique: true,
                        predicate: None,
                        origin: self.span.clone(),
                    },
                    false,
                ),
                ColumnOption::Collation(_) | ColumnOption::DialectSpecific(_) => t.complete = false,
                _ => {}
            }
        }
    }
    fn constraint(&mut self, id: &TableId, t: &mut Table, c: TableConstraint) {
        let primary = matches!(c, TableConstraint::PrimaryKey { .. });
        let unique = !matches!(c, TableConstraint::Index { .. });
        let (name, columns, kind) = match c {
            TableConstraint::PrimaryKey {
                name,
                index_name,
                columns,
                index_type,
                ..
            }
            | TableConstraint::Unique {
                name,
                index_name,
                columns,
                index_type,
                ..
            } => (name.or(index_name), columns, index_type),
            TableConstraint::Index {
                name,
                columns,
                index_type,
                ..
            } => (name, columns, index_type),
            TableConstraint::Check { .. } | TableConstraint::ForeignKey { .. } => return,
            _ => {
                t.complete = false;
                return;
            }
        };
        let Some(keys) = keys(t, &columns, kind) else {
            t.complete = false;
            return;
        };
        self.record(
            id,
            t,
            name.as_ref().map(ident),
            Index {
                keys,
                primary,
                unique,
                predicate: None,
                origin: self.span.clone(),
            },
            false,
        )
    }
    fn remove(&mut self, id: &TableId, t: &mut Table, pos: usize) {
        t.indexes.remove(pos);
        self.names.retain(|(table, _), p| {
            if table != id {
                return true;
            }
            if *p == pos {
                return false;
            }
            if *p > pos {
                *p -= 1
            }
            true
        })
    }
    fn forget(&mut self, id: &TableId, t: &mut Table) {
        t.complete = false;
        t.indexes.clear();
        self.names.retain(|(table, _), _| table != id);
    }
    fn alter(&mut self, id: &TableId, t: &mut Table, op: AlterTableOperation) {
        use AlterTableOperation::*;
        match op {
            AddColumn {
                column_def,
                if_not_exists,
                ..
            } => self.column(id, t, column_def, if_not_exists),
            AddConstraint { constraint, .. } => self.constraint(id, t, constraint),
            DropConstraint {
                name, if_exists, ..
            } => {
                if let Some(&pos) = self.names.get(&(id.clone(), ident(&name))) {
                    self.remove(id, t, pos)
                } else if !if_exists || !t.indexes.is_empty() {
                    self.forget(id, t)
                }
            }
            DropPrimaryKey => {
                if let Some(pos) = t.indexes.iter().position(|i| i.primary) {
                    self.remove(id, t, pos)
                } else {
                    t.complete = false
                }
            }
            DropColumn {
                column_names,
                if_exists,
                ..
            } => {
                for n in column_names {
                    let col = ident(&n);
                    if !t.columns.remove(&col) && !if_exists {
                        t.complete = false
                    }
                    for p in (0..t.indexes.len()).rev() {
                        let i = &t.indexes[p];
                        if i.keys
                            .iter()
                            .any(|k| k == &col || k == &format!("{col} DESC"))
                        {
                            self.remove(id, t, p)
                        } else if i.predicate.is_some()
                            || i.keys
                                .iter()
                                .any(|k| !t.columns.contains(k.trim_end_matches(" DESC")))
                        {
                            t.complete = false;
                            self.remove(id, t, p)
                        }
                    }
                }
            }
            _ => self.forget(id, t),
        }
    }
}

fn keys(t: &Table, cols: &[IndexColumn], kind: Option<IndexType>) -> Option<Vec<String>> {
    if cols.is_empty() || !matches!(kind, None | Some(IndexType::BTree)) {
        return None;
    }
    cols.iter()
        .map(|c| {
            if c.operator_class.is_some() || c.column.options.nulls_first.is_some() {
                return None;
            }
            let mut k = key(&c.column.expr, &|ids| {
                let col = ident(ids.last()?);
                t.columns.contains(&col).then_some(col)
            })?;
            if c.column.options.asc == Some(false) {
                k.push_str(" DESC")
            }
            Some(k)
        })
        .collect()
}

pub fn apply_ddl(
    schema: &mut Schema,
    dialect: Dialect,
    text: &str,
    span: Span,
) -> Result<(), SqlError> {
    let mut m = Migration {
        names: Names::new(),
        span,
    };
    let statements = dialect.parse(text).inspect_err(|_| {
        for t in schema.0.values_mut() {
            t.complete = false
        }
    })?;
    for (id, t) in &mut schema.0 {
        if t.indexes
            .iter()
            .any(|i| i.origin.file == m.span.file && i.origin.start > m.span.start)
        {
            m.forget(id, t);
        }
    }
    for stmt in statements {
        match stmt {
            Statement::CreateTable(c) => {
                let id = table_id(&c.name)?;
                if let Some(t) = schema.0.get_mut(&id) {
                    if !c.if_not_exists {
                        m.forget(&id, t)
                    }
                    continue;
                }
                let mut t = Table::new(
                    &id,
                    !c.columns.is_empty()
                        && c.query.is_none()
                        && c.like.is_none()
                        && c.clone.is_none(),
                );
                for col in c.columns {
                    m.column(&id, &mut t, col, false)
                }
                for constraint in c.constraints {
                    m.constraint(&id, &mut t, constraint)
                }
                schema.0.insert(id, t);
            }
            Statement::CreateIndex(i) => {
                let id = table_id(&i.table_name)?;
                let t = schema
                    .0
                    .entry(id.clone())
                    .or_insert_with(|| Table::new(&id, false));
                let Some(keys) = keys(t, &i.columns, i.using) else {
                    t.complete = false;
                    continue;
                };
                let name = i.name.as_ref().map(table_id).transpose()?.map(|n| n.name);
                m.record(
                    &id,
                    t,
                    name,
                    Index {
                        keys,
                        unique: i.unique,
                        primary: false,
                        predicate: i.predicate.map(|p| p.to_string()),
                        origin: m.span.clone(),
                    },
                    i.if_not_exists,
                )
            }
            Statement::AlterTable {
                name, operations, ..
            } => {
                let id = table_id(&name)?;
                let t = schema
                    .0
                    .entry(id.clone())
                    .or_insert_with(|| Table::new(&id, false));
                for op in operations {
                    m.alter(&id, t, op)
                }
            }
            Statement::Drop {
                object_type,
                names,
                if_exists,
                ..
            } if matches!(object_type, ObjectType::Table | ObjectType::Index) => {
                for n in names {
                    let id = table_id(&n)?;
                    if object_type == ObjectType::Table {
                        schema.0.remove(&id);
                        m.names.retain(|(table, _), _| table != &id);
                    } else {
                        let matches: Vec<_> = m
                            .names
                            .iter()
                            .filter(|((table, name), _)| {
                                name == &id.name
                                    && (id.namespace.is_empty() || table.namespace == id.namespace)
                            })
                            .map(|((table, _), p)| (table.clone(), *p))
                            .collect();
                        if let [(table, p)] = matches.as_slice() {
                            m.remove(table, schema.0.get_mut(table).unwrap(), *p)
                        } else {
                            for (table, t) in &mut schema.0 {
                                if (id.namespace.is_empty() || table.namespace == id.namespace)
                                    && (!if_exists || !t.indexes.is_empty())
                                {
                                    m.forget(table, t)
                                }
                            }
                        }
                    }
                }
            }
            Statement::StartTransaction { .. }
            | Statement::Commit { .. }
            | Statement::Insert(_)
            | Statement::Update { .. }
            | Statement::Delete(_) => {}
            _ => {
                for (id, t) in &mut schema.0 {
                    m.forget(id, t)
                }
            }
        }
    }
    Ok(())
}
