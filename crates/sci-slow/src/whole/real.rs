//! What a real schema lacks for the statements that were really sent.
use super::facts::define;
use super::link::Web;
use super::tables::{self, Growth};
use crate::base::plan::{self, Role, Way};
use crate::base::sql;
use crate::base::{Base, Engine};
use std::collections::BTreeMap;

pub struct Real {
    base: Base,
    /// Nothing where the rows are known: then every table counts.
    growth: Option<BTreeMap<String, Growth>>,
}

pub struct Lack {
    pub table: String,
    pub on: Vec<String>,
    pub index: String,
    /// The project fills this table with use: an event, a job, what users add.
    pub with_use: bool,
}

/// Rows from which a table is one that use fills.
const MANY: f64 = 10_000.0;

impl Real {
    /// `schema`: what the database says it holds; the project says what grows.
    pub fn new(web: &Web, schema: &str) -> Real {
        let mut real = Real::known(schema);
        real.growth = Some(tables::growth(web, &real.base));
        real
    }

    /// A schema whose tables somebody has counted.
    pub fn known(schema: &str) -> Real {
        let mut base = tables::schema(&[define(schema, "schema.sql")]);
        base.engine = Engine::Sqlite;
        Real { base, growth: None }
    }

    /// The indexes that would keep a statement from reading a whole table that grows.
    pub fn lacks(&self, statement: &str) -> Vec<Lack> {
        let mut out: Vec<Lack> = Vec::new();
        for s in sql::read(statement).0 {
            for r in plan::reads(&s, &self.base) {
                let Some(t) = self.base.table(&r.table) else { continue };
                let with_use = match &self.growth {
                    None => true,
                    Some(all) => match all.get(&r.table.to_ascii_lowercase()).filter(|g| !g.why.is_empty()) {
                        Some(g) => g.rows >= MANY,
                        None => continue,
                    },
                };
                let sharp = r.want.iter().any(|n| n.role == Role::Eq && !n.few);
                let on: Vec<String> = r.want.iter().map(|n| if n.plain { format!("\"{}\"", t.real(&n.text)) } else { n.text.clone() }).collect();
                if r.way != Way::Scan || !sharp || out.iter().any(|l| l.table == t.name) {
                    continue;
                }
                let short: String = r.want.iter().take(2).map(|n| format!("_{}", n.text)).collect::<String>().chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
                out.push(Lack { table: t.name.clone(), index: format!("CREATE INDEX idx_{}{short} ON \"{}\"({})", t.name, t.name, on.join(", ")), on, with_use });
            }
        }
        out
    }
}
