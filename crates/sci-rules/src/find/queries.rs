//! Queries that ask the same of the same tables.
use crate::facts::Query;
use crate::plain;
use crate::sql::Sql;
use crate::project::{apart, chance, gather, Found, Project, Spot, What};
use crate::weight;
use std::collections::{BTreeMap, BTreeSet};

struct One<'a> {
    file: usize,
    query: &'a Query,
    /// What it asks that others would not.
    says: f32,
}

fn says(project: &Project, q: &Query) -> f32 {
    let sql = &q.sql;
    let constants: f32 = sql.compared.iter().map(|(_, v)| project.weight(v, 2, sql.conditions.len() + 1)).sum();
    let holes = sql.conditions.iter().filter(|c| c.contains('?')).count() as f32;
    let computed = sql.words.iter().filter(|w| matches!(w.as_str(), "sum" | "count" | "coalesce" | "case" | "group" | "join" | "max" | "min" | "avg" | "distinct" | "exists" | "substr" | "strftime" | "conflict")).count() as f32;
    // Every project looks up a row by its key.
    let trivial = sql.words.len() < 8 && constants < 0.1 || sql.verb == "select" && sql.conditions.len() < 2 && constants < 0.1 && computed == 0.0;
    let length = (sql.words.len() as f32 / 30.0).min(1.5);
    (length + 0.7 * constants + 0.15 * holes + 0.2 * computed.min(4.0)) * if trivial { 0.35 } else { 1.0 }
}

pub fn find(project: &Project) -> Vec<Found> {
    let mut all: Vec<One> = Vec::new();
    for (file, f) in project.own() {
        for query in &f.facts.queries {
            // One table created or altered twice is told with its columns.
            if !matches!(query.sql.verb.as_str(), "create" | "alter") {
                all.push(One { file, query, says: says(project, query) });
            }
        }
    }
    // Alike queries read the same tables.
    let mut by = BTreeMap::<(&str, Vec<&str>), Vec<One>>::new();
    for one in all {
        let tables = one.query.sql.tables.iter().map(String::as_str).collect();
        by.entry((one.query.sql.verb.as_str(), tables)).or_default().push(one);
    }
    let mut out = Vec::new();
    for ((_, tables), mut list) in by {
        list.sort_by(|a, b| b.says.total_cmp(&a.says).then_with(|| (a.file, a.query.lines).cmp(&(b.file, b.query.lines))));
        for group in gather(list, |a, b| alike(a.query, b.query)) {
            out.extend(tell(&tables, group));
        }
    }
    out
}

/// The same words, or nearly the same conditions for nearly the same columns.
fn alike(a: &Query, b: &Query) -> bool {
    let (a, b) = (&a.sql, &b.sql);
    // How many rows are wanted is not the question.
    let asked = |s: &Sql| s.words.iter().take_while(|w| *w != "limit").cloned().collect::<Vec<_>>();
    if asked(a) == asked(b) {
        return true;
    }
    let columns = |s: &Sql| s.columns.iter().cloned().collect::<BTreeSet<_>>();
    let (x, y) = (columns(a), columns(b));
    let share = x.intersection(&y).count() as f32 / x.union(&y).count().max(1) as f32;
    let firm = a.conditions.len() > 1 || a.compared.iter().any(|(_, v)| weight::text(v) > 0.3) || x.len() > 3;
    if a.conditions.is_empty() || b.conditions.is_empty() || !firm || share < 0.6 {
        return false;
    }
    // One asks for any value where the other has its own.
    let open = |c: &str| c.split_once(" = ").map(|(left, _)| format!("{left} = ?"));
    let other = |c: &String| b.conditions.contains(c) || open(c).is_some_and(|o| o == *c && b.conditions.iter().any(|d| open(d).as_ref() == Some(&o)) || b.conditions.contains(&o));
    let met = a.conditions.iter().filter(|c| other(c)).count();
    let most = a.conditions.len().max(b.conditions.len());
    let grouped = |s: &Sql| s.words.iter().any(|w| w == "group" || w == "join");
    met == most && (most > 1 || a.conditions == b.conditions) || met > 0 && met + 1 == most && share == 1.0 && (met > 1 || grouped(a) && grouped(b))
}

fn tell(tables: &[&str], group: Vec<One>) -> Option<Found> {
    let spots: Vec<Spot> = group.iter().map(|o| Spot { file: o.file, lines: o.query.lines, name: o.query.name.clone(), shared: false, local: false }).collect();
    let first = group.first()?;
    if spots.len() < 2 {
        return None;
    }
    let files = apart(&spots);
    // The tables are not known: a wrapper around another query.
    if tables.iter().all(|t| t.is_empty() || t.contains('?')) {
        return None;
    }
    let mut evidence = first.says * (1.0 + 0.3 * (spots.len().min(6) - 2) as f32);
    if files == 1 {
        evidence *= 0.7;
    }
    let mut drift = Vec::new();
    let differs = group.iter().filter(|o| o.query.sql.words != first.query.sql.words).count();
    if differs > 0 {
        evidence *= 0.85;
        let own = |o: &One| o.query.sql.words.iter().cloned().collect::<BTreeSet<String>>();
        let all: Vec<BTreeSet<String>> = group.iter().map(own).collect();
        let common = all.iter().skip(1).fold(all[0].clone(), |a, b| a.intersection(b).cloned().collect());
        let extra: BTreeSet<&str> = all.iter().flatten().filter(|w| !common.contains(*w) && w.len() > 1).map(String::as_str).collect();
        if !extra.is_empty() {
            drift.push(format!("not in all of them: {}", extra.into_iter().take(8).map(|w| format!("`{}`", plain::short(w, 30))).collect::<Vec<_>>().join(", ")));
        }
    }
    // Without a condition it says no more than the name of the table.
    if first.query.sql.conditions.is_empty() && first.query.sql.words.len() < 25 {
        evidence *= 0.5;
    }
    let conditions = first.query.sql.conditions.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    let of = tables.join(", ");
    let shares = vec![if conditions.is_empty() { format!("{} {of}", first.query.sql.verb) } else { format!("{} {of} where {conditions}", first.query.sql.verb) }];
    Some(Found { what: What::Query, spots, shares, drift, chance: chance(evidence, 0.9), done_by: None, apart: false, topic: format!("{} {}", first.query.sql.verb, tables.join(" ")), joined: 1, least: 1.0, way: 0, variants: false, proof: [evidence, first.query.sql.conditions.len() as f32, first.query.sql.words.len() as f32, differs as f32] })
}
