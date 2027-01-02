//! `schema.prisma`, that no language of ours reads.
use super::super::sql::{Column, Define};
use super::super::{plain, Engine};
use super::Maker;

pub fn engine(source: &str) -> Engine {
    let of = |w: &str| source.lines().any(|l| l.trim_start().starts_with("provider") && l.contains(w));
    if of("sqlite") {
        Engine::Sqlite
    } else if of("mysql") {
        Engine::Mysql
    } else if of("postgres") || of("cockroach") {
        Engine::Postgres
    } else {
        Engine::Unknown
    }
}

/// Models with their columns and keys, and the line of each.
pub fn read(source: &str) -> Vec<(Define, u32)> {
    let mut out = Vec::new();
    let mut model: Option<(String, u32, Vec<Column>, Vec<(Vec<String>, bool)>, Vec<Vec<String>>)> = None;
    let fields = |l: &str| -> Vec<String> { l.split_once('[').and_then(|x| x.1.split_once(']')).map_or(Vec::new(), |x| x.0.split(',').map(|f| f.split('(').next().unwrap_or(f).trim().to_owned()).collect()) };
    let mut mapped: Option<String> = None;
    let mysql = engine(source) == Engine::Mysql;
    for (n, line) in source.lines().enumerate() {
        let l = line.split("//").next().unwrap_or("").trim();
        if let Some(name) = l.strip_prefix("model ").and_then(|r| r.split_whitespace().next()) {
            model = Some((name.to_owned(), n as u32 + 1, Vec::new(), Vec::new(), Vec::new()));
            continue;
        }
        let Some((name, at, cols, keys, indexes)) = &mut model else { continue };
        if l == "}" {
            let (name, at) = (name.clone(), *at);
            out.push((Define::Table { name: name.clone(), cols: std::mem::take(cols), keys: std::mem::take(keys), foreign: Vec::new(), special: None, exists: false }, at));
            for on in std::mem::take(indexes) {
                out.push((Define::Index { name: String::new(), table: name.clone(), on: on.into_iter().map(plain).collect(), unique: false, partial: false, exists: false }, at));
            }
            if let Some(m) = mapped.take() {
                out.push((Define::Model { model: m, table: name.clone(), maker: Maker::Prisma }, at));
            }
            out.push((Define::Model { model: name.clone(), table: name, maker: Maker::Prisma }, at));
            model = None;
        } else if l.starts_with("@@id") || l.starts_with("@@unique") {
            keys.push((fields(l), l.starts_with("@@id")));
        } else if let Some(m) = l.strip_prefix("@@map(\"") {
            mapped = m.split('"').next().map(str::to_owned);
        } else if l.starts_with("@@index") {
            indexes.push(fields(l));
        } else if !l.is_empty() && !l.starts_with("@@") {
            let mut w = l.split_whitespace();
            let (Some(field), Some(ty)) = (w.next(), w.next()) else { continue };
            // The other side of a relation is no column.
            if let Some(r) = l.split_once("@relation") {
                if mysql && r.1.contains("fields:") {
                    indexes.push(fields(r.1));
                }
                continue;
            }
            if ty.ends_with("[]") {
                continue;
            }
            cols.push(Column { name: field.into(), ty: ty.trim_end_matches('?').to_ascii_lowercase(), primary: l.contains("@id"), unique: l.contains("@unique"), also: l.split_once("@map(\"").and_then(|x| x.1.split('"').next()).map(str::to_owned), ..Column::default() });
        }
    }
    out
}
