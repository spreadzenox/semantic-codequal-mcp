//! The database of a project: what its tables hold and how they are found.
pub mod orm;
pub mod plan;
pub mod sql;

use sql::{Column, Define, Key};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Unknown,
    Sqlite,
    Postgres,
    Mysql,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    pub name: String,
    pub on: Vec<Key>,
    pub unique: bool,
    /// Holds only some of the rows.
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub name: String,
    pub cols: Vec<Column>,
    pub indexes: Vec<Index>,
    /// Columns that lead to another table, where the engine or the library
    /// makes their index itself.
    pub special: Option<String>,
    pub path: String,
    pub line: u32,
    pub maker: orm::Maker,
}

impl Table {
    pub fn col(&self, name: &str) -> Option<&Column> {
        self.cols.iter().find(|c| alike(&c.name, name) || c.also.as_deref().is_some_and(|a| alike(a, name))).or_else(|| self.cols.iter().find(|c| alike(&c.name, &format!("{name}_id"))))
    }

    /// `owner` of a model is kept in `owner_id`.
    pub fn real<'a>(&'a self, name: &'a str) -> &'a str {
        self.col(name).map_or(name, |c| &c.name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.col(name).is_some() || self.special.as_ref().is_none_or(|m| m.to_ascii_lowercase().starts_with("fts")) && matches!(name.to_ascii_lowercase().as_str(), "rowid" | "oid" | "_rowid_")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Base {
    /// By name in lower case.
    pub tables: BTreeMap<String, Table>,
    pub engine: Engine,
    /// Names of models, without case nor `_`: their tables.
    models: BTreeMap<String, String>,
}

/// `userId` and `user_id` are one column to whoever maps them.
pub fn alike(a: &str, b: &str) -> bool {
    let letters = |s: &str| s.bytes().filter(|c| *c != b'_').map(|c| c.to_ascii_lowercase()).collect::<Vec<u8>>();
    a.eq_ignore_ascii_case(b) || letters(a) == letters(b)
}

fn flat(name: &str) -> String {
    name.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase()
}

impl Base {
    pub fn table(&self, name: &str) -> Option<&Table> {
        let low = name.to_ascii_lowercase();
        if let Some(t) = self.tables.get(&low) {
            return Some(t);
        }
        if let Some(t) = self.models.get(&flat(name)).and_then(|t| self.tables.get(t)) {
            return Some(t);
        }
        // `OrderItem` is kept in `order_items`.
        let one = orm::snake(name);
        let many = [format!("{one}s"), format!("{one}es"), one.strip_suffix('y').map_or(String::new(), |s| format!("{s}ies")), if one.ends_with("person") { one.replace("person", "people") } else { String::new() }, one.clone()];
        many.iter().find_map(|n| self.tables.get(n))
    }

    /// Adds a definition; the files must come in the order they are run.
    pub fn define(&mut self, d: Define, path: &str, line: u32) {
        let low = |s: &str| s.to_ascii_lowercase();
        match d {
            Define::Table { name, cols, keys, foreign, special, .. } => {
                // `IF NOT EXISTS`, or a schema written twice: the fuller one.
                if self.table(&name).is_some_and(|t| t.cols.len() >= cols.len() && !t.cols.is_empty()) {
                    return;
                }
                let mut t = Table { name: name.clone(), special, path: path.into(), line, ..Table::default() };
                for c in &cols {
                    t.indexes.extend(own(c));
                }
                for (on, primary) in keys {
                    t.indexes.push(Index { name: if primary { "primary key" } else { "unique" }.into(), on: on.into_iter().map(plain).collect(), unique: true, partial: false });
                }
                if self.engine == Engine::Mysql {
                    let refers = cols.iter().filter(|c| c.refers.is_some()).map(|c| vec![c.name.clone()]);
                    t.indexes.extend(foreign.into_iter().chain(refers).map(|on| Index { name: "foreign key".into(), on: on.into_iter().map(plain).collect(), unique: false, partial: false }));
                }
                t.cols = cols;
                if let Some(old) = self.tables.remove(&low(&name)) {
                    t.indexes.extend(old.indexes);
                }
                self.tables.insert(low(&name), t);
            }
            Define::Column { table, col } => {
                if let Some(t) = self.tables.get_mut(&low(&table)) {
                    if t.col(&col.name).is_none() {
                        t.indexes.extend(own(&col));
                        t.cols.push(col);
                    }
                }
            }
            Define::Index { name, table, on, unique, partial, .. } => {
                // The table may be defined in a file that comes later.
                let t = self.tables.entry(low(&table)).or_insert_with(|| Table { name: table.clone(), path: path.into(), line, ..Table::default() });
                let new = Index { name, on, unique, partial };
                if !t.indexes.contains(&new) {
                    t.indexes.push(new);
                }
            }
            Define::DropIndex(name) => self.tables.values_mut().for_each(|t| t.indexes.retain(|i| i.name.is_empty() || !i.name.eq_ignore_ascii_case(&name))),
            Define::DropTable(name) => {
                // The down of a migration, or a test: the table is still there.
                let _ = name;
            }
            Define::Rename(from, to) => {
                if let Some(mut t) = self.tables.remove(&low(&from)) {
                    t.name = to.clone();
                    self.tables.entry(low(&to)).or_insert(t);
                }
            }
            Define::Model { model, table, maker } => {
                if let Some(t) = self.tables.get_mut(&low(&table)) {
                    t.maker = maker;
                }
                self.models.insert(flat(&model), low(&table));
            }
        }
    }
}

pub fn plain(text: impl Into<String>) -> Key {
    Key { text: text.into(), plain: true }
}

/// The index that a column brings with it.
fn own(c: &Column) -> Option<Index> {
    let name = if c.primary { "primary key" } else if c.unique { "unique" } else { "index" };
    (c.primary || c.unique || c.indexed).then(|| Index { name: name.into(), on: vec![plain(c.name.clone())], unique: c.primary || c.unique, partial: false })
}
