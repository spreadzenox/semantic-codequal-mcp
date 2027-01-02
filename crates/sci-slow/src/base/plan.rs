//! How a database would find the rows of a statement: through which index, or
//! by reading the table from end to end.
use super::sql::{cols, Block, Cmp, Col, Cond, Side, Statement};
use super::{alike, Base, Engine, Index, Table};

/// How one table is read by one block.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub table: String,
    pub block: usize,
    pub way: Way,
    /// Runs once per row of the block around it.
    pub again: bool,
    /// The index that would avoid it, best columns first.
    pub want: Vec<Need>,
    /// Text that no index helps as it is written, and what to write.
    pub defeats: Vec<Defeat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Way {
    /// One row, by a unique key.
    One,
    Index,
    /// In the order of an index, until enough rows are found.
    Walk,
    /// The whole table, on purpose: nothing chooses its rows.
    All,
    /// The whole table, to keep some rows.
    Scan,
}

/// A column of the wanted index.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Need {
    pub text: String,
    pub role: Role,
    pub plain: bool,
    /// Held by many rows: a status, or a value written in the query.
    pub few: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Eq,
    Range,
    Order,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Defeat {
    /// `lower(email) = ?`: an index on the same expression.
    Made(String),
    /// `created_at LIKE '2026-01-01%'`, `date(created_at) = ?`
    Day(String, String),
    /// `LIKE '%x%'`
    Within(String),
}

struct Cx<'a> {
    base: &'a Base,
    blocks: &'a [Block],
}

/// A test on table `t` whose other side is known.
struct Known<'a> {
    left: &'a Side,
    cmp: Cmp,
    literal: bool,
}

pub fn reads(s: &Statement, base: &Base) -> Vec<Read> {
    let cx = Cx { base, blocks: &s.blocks };
    (0..s.blocks.len()).flat_map(|b| cx.block(b)).collect()
}

impl<'a> Cx<'a> {
    /// The table of a block that a column belongs to: its position in `from`,
    /// or `None` when it is of a block around, or nobody's.
    fn owner(&self, b: usize, c: &Col) -> Option<usize> {
        let from = &self.blocks[b].from;
        match &c.table {
            Some(t) => from.iter().position(|f| alike(&f.alias, t)).or_else(|| from.iter().position(|f| alike(&f.name, t))),
            None if from.len() == 1 => Some(0).filter(|_| self.base.table(&from[0].name).is_none_or(|t| t.cols.is_empty() || t.has(&c.name)) || self.blocks[b].within.is_none()),
            None => from.iter().position(|f| self.base.table(&f.name).is_some_and(|t| t.has(&c.name))),
        }
    }

    /// Is this side known when only the tables `bound` have been read?
    fn known(&self, b: usize, s: &Side, bound: &[usize]) -> bool {
        match s {
            Side::Hole | Side::Value(_) | Side::Rows => true,
            _ => cols(s).iter().all(|c| self.owner(b, c).is_none_or(|o| bound.contains(&o))),
        }
    }

    fn tests<'c>(&self, b: usize, t: usize, conds: impl Iterator<Item = &'c Cond>, bound: &[usize]) -> Vec<Known<'c>> {
        let mut out = Vec::new();
        // A library that joins its tests with `and(…)` gives them as one part.
        let mut flat: Vec<&'c Cond> = Vec::new();
        let mut stack: Vec<&'c Cond> = conds.collect();
        while let Some(c) = stack.pop() {
            match c {
                Cond::And(all) => stack.extend(all),
                c => flat.push(c),
            }
        }
        for c in flat {
            let Cond::Test { left, cmp, right } = c else { continue };
            let mine = |s: &Side| !cols(s).is_empty() && cols(s).iter().all(|c| self.owner(b, c) == Some(t));
            let literal = |s: &Side| matches!(s, Side::Value(Some(_)));
            if mine(left) && self.known(b, right, bound) {
                out.push(Known { left, cmp: *cmp, literal: literal(right) });
            } else if mine(right) && self.known(b, left, bound) && matches!(cmp, Cmp::Eq | Cmp::Range) {
                out.push(Known { left: right, cmp: *cmp, literal: literal(left) });
            }
        }
        out
    }

    fn block(&self, b: usize) -> Vec<Read> {
        let block = &self.blocks[b];
        let mut out = Vec::new();
        let mut bound: Vec<usize> = Vec::new();
        // Asked again for each row of the block around it when it names one.
        let again = block.within.is_some() && self.leans(b);
        while bound.len() < block.from.len() {
            // The table right of a `LEFT JOIN` comes after those before it.
            let free: Vec<usize> = (0..block.from.len()).filter(|t| !bound.contains(t) && (!block.from[*t].after || (0..*t).all(|p| bound.contains(&p)))).collect();
            let ways: Vec<(usize, Way)> = free.iter().map(|t| (*t, self.way(b, *t, &bound))).collect();
            // The best way first; among whole reads, the table that opens the
            // others, then the one with a test of its own.
            let opens = |t: usize| {
                let mut then = bound.clone();
                then.push(t);
                free.iter().filter(|o| **o != t && self.way(b, **o, &then) <= Way::Index).count()
            };
            let Some((t, way)) = ways.into_iter().min_by_key(|(t, w)| (*w >= Way::Walk && *w != Way::Walk, if *w >= Way::All { usize::MAX - opens(*t) } else { 0 }, *w == Way::All, *w, *t)) else { break };
            if let Some(table) = self.base.table(&block.from[t].name).filter(|t| !t.cols.is_empty() || t.special.is_some()) {
                let (want, defeats) = if way == Way::Scan || way == Way::Walk { self.want(b, t, table, &bound) } else { Default::default() };
                out.push(Read { table: table.name.clone(), block: b, way, again: again || !bound.is_empty(), want, defeats });
            }
            bound.push(t);
        }
        out
    }

    /// Does the block name a table of a block around it?
    fn leans(&self, b: usize) -> bool {
        fn sides<'c>(c: &'c Cond, out: &mut Vec<&'c Side>) {
            match c {
                Cond::And(l) | Cond::Or(l) => l.iter().for_each(|c| sides(c, out)),
                Cond::Test { left, right, .. } => out.extend([left, right]),
                _ => {}
            }
        }
        let mut all = Vec::new();
        self.blocks[b].cond.iter().for_each(|c| sides(c, &mut all));
        all.into_iter().flat_map(cols).any(|c| self.owner(b, &c).is_none() && (c.table.is_some() || self.blocks[b].from.len() == 1))
    }

    fn way(&self, b: usize, t: usize, bound: &[usize]) -> Way {
        let block = &self.blocks[b];
        let Some(table) = self.base.table(&block.from[t].name) else { return Way::Index };
        if table.cols.is_empty() && table.special.is_none() {
            return Way::Index;
        }
        let tests = self.tests(b, t, block.cond.iter(), bound);
        if let Some(way) = self.by_index(table, &tests) {
            return way;
        }
        // Each side of an `OR` through its own index.
        for c in &block.cond {
            let Cond::Or(any) = c else { continue };
            let each = |c: &Cond| {
                let of = if let Cond::And(all) = c { all.as_slice() } else { std::slice::from_ref(c) };
                self.by_index(table, &self.tests(b, t, of.iter(), bound)).is_some()
            };
            if any.iter().all(each) {
                return Way::Index;
            }
        }
        // The full text module finds its own rows.
        if table.special.is_some() && block.cond.iter().any(|c| *c == Cond::Other) {
            return Way::Index;
        }
        let filtered = tests.iter().any(|k| k.cmp != Cmp::Not) || block.cond.iter().any(|c| matches!(c, Cond::Or(_)));
        if block.limit.is_some() && bound.is_empty() && !block.totals && self.ordered(b, t, table, &tests) {
            return Way::Walk;
        }
        // `SELECT max(id)` reads one end of an index.
        if block.totals && !filtered && block.picks.len() == 1 && table.indexes.iter().any(|i| !i.partial && i.on.first().is_some_and(|k| alike(&k.text, &block.picks[0].name))) {
            return Way::Index;
        }
        // The rows of a page are cut after they are sorted.
        let sorted = block.limit.is_some() && !block.order.is_empty() && block.group.is_empty();
        if filtered || sorted { Way::Scan } else { Way::All }
    }

    /// Does an index give the rows in the order asked?
    fn ordered(&self, b: usize, t: usize, table: &Table, tests: &[Known]) -> bool {
        let block = &self.blocks[b];
        if !block.group.is_empty() {
            return false;
        }
        let Some((first, _)) = block.order.first() else { return tests.is_empty() };
        let Side::Col(c) = first else { return false };
        self.owner(b, c) == Some(t) && (self.rowid(table, &c.name) || table.indexes.iter().any(|i| !i.partial && i.on.first().is_some_and(|k| alike(&k.text, &c.name))))
    }

    fn rowid(&self, table: &Table, col: &str) -> bool {
        table.special.as_ref().is_none_or(|m| m.to_ascii_lowercase().starts_with("fts")) && matches!(col.to_ascii_lowercase().as_str(), "rowid" | "_rowid_" | "oid")
    }

    fn by_index(&self, table: &Table, tests: &[Known]) -> Option<Way> {
        // `col = ?` or the very expression of the index.
        let fits = |k: &Known, key: &super::sql::Key| match k.left {
            Side::Col(c) => key.plain && alike(table.real(&c.name), &key.text),
            Side::Made { text, .. } => !key.plain && same(text, &key.text),
            _ => false,
        };
        let points = |k: &Known| matches!(k.cmp, Cmp::Eq | Cmp::In | Cmp::Null);
        let ranges = |k: &Known| matches!(k.cmp, Cmp::Range) || k.cmp == Cmp::Prefix && self.base.engine == Engine::Mysql;
        if tests.iter().any(|k| matches!(k.left, Side::Col(c) if self.rowid(table, &c.name)) && (points(k) || ranges(k))) {
            return Some(Way::One);
        }
        let mut best = None;
        for i in table.indexes.iter().filter(|i| usable(i)) {
            let eq = i.on.iter().take_while(|key| tests.iter().any(|k| points(k) && fits(k, key))).count();
            let way = if i.unique && eq == i.on.len() {
                Way::One
            } else if eq > 0 || i.on.first().is_some_and(|key| tests.iter().any(|k| ranges(k) && fits(k, key))) {
                Way::Index
            } else {
                continue;
            };
            best = Some(best.map_or(way, |b: Way| b.min(way)));
        }
        best
    }

    fn want(&self, b: usize, t: usize, table: &Table, bound: &[usize]) -> (Vec<Need>, Vec<Defeat>) {
        let block = &self.blocks[b];
        let (mut want, mut defeats): (Vec<Need>, Vec<Defeat>) = Default::default();
        // An `OR` wants an index for each side: those of its first tests.
        let any: Vec<&Cond> = block.cond.iter().flat_map(|c| if let Cond::Or(l) = c { l.iter().collect() } else { Vec::new() }).collect();
        let own = self.tests(b, t, block.cond.iter(), bound);
        let from_or = own.iter().all(|k| k.cmp == Cmp::Not);
        let tests = if from_or { self.tests(b, t, any.into_iter(), bound) } else { own };
        let need = |text: &str, role, plain| Need { text: text.to_owned(), role, plain, few: coarse(text, table) == 1 };
        for k in &tests {
            match (k.left, k.cmp) {
                (_, Cmp::Not) => {}
                // `deleted_at IS NULL` is true of most rows: no index is worth it.
                (_, Cmp::Null) => {}
                (Side::Col(c), Cmp::Eq | Cmp::In) => {
                    let n = need(table.real(&c.name), Role::Eq, true);
                    want.push(Need { few: n.few || k.literal, ..n });
                }
                (Side::Col(c), Cmp::Range) => want.push(need(&c.name, Role::Range, true)),
                (Side::Col(c), Cmp::Like | Cmp::Prefix) => {
                    if dated(&c.name, table) {
                        defeats.push(Defeat::Day(c.name.clone(), format!("{} LIKE", c.name)));
                        want.push(need(&c.name, Role::Range, true));
                    } else {
                        defeats.push(Defeat::Within(c.name.clone()));
                    }
                }
                (Side::Col(c), Cmp::Within) => defeats.push(Defeat::Within(c.name.clone())),
                (Side::Made { by, text, of }, _) => {
                    let day = matches!(by.as_str(), "date" | "substr" | "substring" | "left" | "date_trunc" | "strftime" | "year" | "month" | "to_char" | "datetime" | "julianday");
                    if let (true, [c]) = (day, &of[..]) {
                        if dated(&c.name, table) {
                            defeats.push(Defeat::Day(c.name.clone(), text.clone()));
                            want.push(need(&c.name, Role::Range, true));
                            continue;
                        }
                    }
                    let steady = !text.is_empty() && matches!(by.as_str(), "lower" | "upper" | "trim" | "json_extract" | "->>" | "->" | "#>>" | "coalesce" | "json_value" | "json_unquote");
                    if steady && matches!(k.cmp, Cmp::Eq | Cmp::In) {
                        defeats.push(Defeat::Made(text.clone()));
                        want.push(need(text, Role::Eq, false));
                    }
                }
                _ => {}
            }
        }
        // The order of the page, when nothing but equalities comes before it.
        let ranged = want.iter().any(|n| n.role == Role::Range);
        if let Some((Side::Col(c), _)) = block.order.first() {
            if !ranged && bound.is_empty() && self.owner(b, c) == Some(t) && block.group.is_empty() && !want.iter().any(|n| alike(&n.text, &c.name)) {
                want.push(need(&c.name, Role::Order, true));
            }
        }
        // What tells rows apart comes first; a range or an order ends the key.
        want.sort_by_key(|n| (n.role, n.few));
        want.dedup_by(|a, b| alike(&a.text, &b.text));
        if let Some(cut) = want.iter().position(|n| n.role != Role::Eq) {
            want.truncate(cut + 1);
        }
        if from_or && tests.len() > 1 {
            // One index per side.
            want.retain(|n| n.role == Role::Eq);
        }
        (want, defeats)
    }
}

fn usable(i: &Index) -> bool {
    !i.partial || i.unique
}

pub fn same(a: &str, b: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '"' | '`' | '(' | ')')).collect::<String>().to_ascii_lowercase();
    bare(a) == bare(b)
}

/// A column that holds a moment.
pub fn dated(name: &str, table: &Table) -> bool {
    let n = name.to_ascii_lowercase();
    n == "ts" || n == "at" || n == "date" || n == "day" || n == "time" || ["_at", "_on", "_ts", "_date", "_time", "timestamp", "createdat", "updatedat"].iter().any(|e| n.ends_with(e)) || table.col(name).is_some_and(|c| c.ty.starts_with("timestamp") || c.ty.starts_with("date"))
}

/// A column with a few values, each held by many rows: 1; else 0.
pub fn coarse(name: &str, table: &Table) -> u8 {
    let n = name.to_ascii_lowercase();
    let few = ["status", "state", "type", "kind", "enabled", "active", "deleted", "category", "channel", "verdict", "role", "level", "direction", "decision", "outcome", "priority", "regime", "archived", "processed", "read", "done", "source", "signal", "actor", "mode", "provider", "platform", "lang", "language", "locale", "country", "currency", "gender", "visibility", "published", "completed", "class", "tier", "stage", "severity", "result", "funnel_state"];
    let word = n.rsplit('_').next().unwrap_or(&n);
    (few.contains(&n.as_str()) || few.contains(&word) || n.starts_with("is_") || n.starts_with("has_") || n.starts_with("is") && name.chars().nth(2).is_some_and(char::is_uppercase) || table.col(name).is_some_and(|c| c.ty.starts_with("bool"))) as u8
}

#[cfg(test)]
mod tests {
    use super::super::sql;
    use super::*;

    const SCHEMA: &str = "CREATE TABLE touches (id TEXT PRIMARY KEY, campaign_id TEXT, contact_id TEXT, status TEXT, created_at TEXT, k TEXT UNIQUE);
        CREATE INDEX ic ON touches(campaign_id);
        CREATE TABLE contacts (id TEXT PRIMARY KEY, email TEXT, phone TEXT);
        CREATE TABLE events (id INTEGER PRIMARY KEY, ts TEXT, type TEXT, payload TEXT); CREATE INDEX ie ON events(ts, type);
        CREATE VIRTUAL TABLE notes USING fts5(type, ref, body);";

    fn base() -> Base {
        let mut b = Base { engine: Engine::Sqlite, ..Base::default() };
        for d in sql::read(SCHEMA).1 {
            b.define(d, "schema.sql", 1);
        }
        b
    }

    fn plan(q: &str) -> Vec<(String, Way, Vec<String>)> {
        let s = sql::read(q).0.remove(0);
        reads(&s, &base()).into_iter().map(|r| (r.table, r.way, r.want.into_iter().map(|n| n.text).collect())).collect()
    }

    #[test]
    fn keys_and_indexes_are_used() {
        assert_eq!(plan("SELECT * FROM touches WHERE id=?")[0].1, Way::One);
        assert_eq!(plan("SELECT * FROM touches WHERE campaign_id=? AND status='x'")[0].1, Way::Index);
        assert_eq!(plan("SELECT * FROM events WHERE ts>?")[0].1, Way::Index);
        assert_eq!(plan("SELECT * FROM touches WHERE id=? OR k=?")[0].1, Way::Index);
    }

    #[test]
    fn whole_reads_name_the_index_they_want() {
        assert_eq!(plan("SELECT count(*) FROM touches WHERE status='sent' AND contact_id=? AND created_at>?"), [("touches".into(), Way::Scan, vec!["contact_id".into(), "status".into(), "created_at".into()])]);
        assert_eq!(plan("SELECT 1 FROM contacts WHERE lower(email)=?"), [("contacts".into(), Way::Scan, vec!["lower(email)".into()])]);
        assert_eq!(plan("SELECT * FROM touches WHERE created_at LIKE ?")[0].2, ["created_at"]);
        assert_eq!(plan("SELECT * FROM touches ORDER BY created_at DESC LIMIT 5"), [("touches".into(), Way::Scan, vec!["created_at".into()])]);
        assert_eq!(plan("SELECT * FROM notes WHERE type=? AND ref=?")[0].1, Way::Scan);
        assert_eq!(plan("SELECT * FROM notes WHERE notes MATCH ?")[0].1, Way::Index);
        assert_eq!(plan("SELECT * FROM notes WHERE rowid=?")[0].1, Way::One);
    }

    #[test]
    fn an_and_of_equalities_uses_its_index() {
        let mut s = sql::read("SELECT * FROM touches").0.remove(0);
        let test = |name: &str| Cond::Test { left: Side::Col(Col { table: None, name: name.into() }), cmp: Cmp::Eq, right: Side::Value(None) };
        s.blocks[0].cond.push(Cond::And(vec![test("campaign_id"), test("status")]));
        assert_eq!(reads(&s, &base())[0].way, Way::Index);
    }

    #[test]
    fn an_order_already_kept_is_walked() {
        assert_eq!(plan("SELECT * FROM events ORDER BY ts DESC LIMIT 10")[0].1, Way::Walk);
        assert_eq!(plan("SELECT * FROM events WHERE type='a' ORDER BY id DESC LIMIT 10")[0].1, Way::Walk);
        assert_eq!(plan("SELECT count(*) FROM events")[0].1, Way::All);
        assert_eq!(plan("SELECT max(id) FROM events")[0].1, Way::Index);
    }

    #[test]
    fn a_join_starts_where_the_others_open() {
        let p = plan("SELECT * FROM touches t JOIN contacts c ON c.id=t.contact_id WHERE t.status='x'");
        assert_eq!((p[0].0.as_str(), p[0].1), ("touches", Way::Scan));
        assert_eq!((p[1].0.as_str(), p[1].1), ("contacts", Way::One));
        let p = plan("SELECT * FROM contacts c WHERE c.phone=? AND EXISTS (SELECT 1 FROM touches t WHERE t.contact_id=c.id)");
        assert_eq!((p[1].0.as_str(), p[1].1), ("touches", Way::Scan));
    }
}
