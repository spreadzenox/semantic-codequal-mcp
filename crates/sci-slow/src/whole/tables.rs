//! Which tables grow, and how it is known: rows added by what happens, never
//! emptied, tied to another table that grows.
use super::facts::File;
use super::link::Web;
use super::starts::When;
use crate::base::plan::dated;
use crate::base::sql::{Define, Verb};
use crate::base::Base;
use crate::size::{self, words, Level};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Growth {
    pub rows: f64,
    /// For the reader.
    pub why: String,
}

/// What is written down each time something happens.
const LOGS: &[&str] = &["log", "logs", "event", "events", "history", "histories", "audit", "audits", "usage", "usages", "activity", "activities", "metric", "metrics", "trace", "traces", "run", "runs", "execution", "executions", "attempt", "attempts", "view", "views", "click", "clicks", "ping", "pings", "reading", "readings", "sample", "samples", "measurement", "measurements", "tick", "ticks", "message", "messages", "notification", "notifications", "impression", "impressions"];
/// What users and the outside add.
const DATA: &[&str] = &["call", "calls", "contact", "contacts", "lead", "leads", "delivery", "deliveries", "email", "emails", "chunk", "chunks", "embedding", "embeddings", "memory", "memories", "game", "games", "move", "moves", "score", "scores", "booking", "bookings", "appointment", "appointments", "like", "likes", "follow", "follows", "upload", "uploads", "conversation", "conversations", "thread", "threads", "snapshot", "snapshots", "article", "articles", "user", "users", "item", "items", "session", "sessions", "response", "responses", "request", "requests", "review", "reviews", "rating", "ratings", "bookmark", "bookmarks", "note", "notes", "reply", "replies", "vote", "votes", "purchase", "purchases", "product", "products", "listing", "listings", "file", "files", "page", "pages", "docs", "document", "documents", "sale", "sales", "expense", "expenses", "token", "tokens", "reaction", "reactions", "attachment", "attachments", "reservation", "reservations", "match", "matches", "trade", "trades", "candle", "candles", "price", "prices"];
/// What the program itself fills, or a person by hand, a few at a time.
const FEW: &[&str] = &["setting", "settings", "config", "configs", "configuration", "flag", "flags", "version", "versions", "migration", "migrations", "step", "steps", "type", "types", "role", "roles", "permission", "permissions", "category", "categories", "plan", "plans", "state", "country", "countries", "currency", "currencies", "language", "languages", "feature", "features", "template", "templates", "tool", "tools", "preference", "preferences", "option", "options", "status", "statuses", "meta", "metadata", "schema", "lock", "locks", "counter", "counters", "workspace", "workspaces", "organization", "organizations", "tenant", "tenants", "team", "teams", "department", "departments", "channel", "channels", "provider", "providers", "model", "models", "rule", "rules", "policy", "policies", "credential", "credentials", "passkey", "passkeys", "secret", "secrets", "certificate", "certificates", "webhook", "webhooks", "integration", "integrations", "sqlite_master"];

pub fn seeds(name: &str) -> bool {
    words(name).iter().any(|w| matches!(w.as_str(), "ensure" | "seed" | "seeds" | "init" | "migrate" | "migration" | "setup" | "bootstrap" | "install" | "populate" | "fixtures" | "defaults" | "sync" | "demo" | "test"))
}

/// The column whose key gives this table one row per thing it names.
fn one_per(t: &crate::base::Table) -> Option<String> {
    let key_of_other = |c: &crate::base::sql::Column| {
        let low = c.name.to_ascii_lowercase();
        let by_name = low.strip_suffix("_id").is_some_and(|s| !s.is_empty() && s != "id");
        c.refers.is_some() && (c.primary || c.unique) || c.primary && by_name
    };
    if let Some(c) = t.cols.iter().find(|c| key_of_other(c)) {
        return Some(c.name.clone());
    }
    t.indexes
        .iter()
        .find(|i| i.unique && i.on.len() == 1)
        .and_then(|i| t.cols.iter().find(|c| crate::base::alike(&i.on[0].text, &c.name) && c.refers.is_some()))
        .map(|c| c.name.clone())
}

pub fn growth(web: &Web, base: &Base) -> BTreeMap<String, Growth> {
    let mut out: BTreeMap<String, Growth> = BTreeMap::new();
    let mut added: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    let mut changed: Vec<String> = Vec::new();
    for (i, file) in web.files.iter().enumerate() {
        for (k, a) in file.asks.iter().enumerate() {
            let into = a.said.into.to_ascii_lowercase();
            match a.said.verb {
                Verb::Insert | Verb::Upsert => added.entry(into).or_default().push((i, k)),
                Verb::Update => changed.push(into),
                _ => {}
            }
        }
    }
    let name = |t: &str| {
        let w = words(t);
        let last = w.last().map_or("", String::as_str).to_owned();
        let few = FEW.contains(&last.as_str()) || last.starts_with("key") && w.iter().any(|x| x == "api") || w.first().is_some_and(|x| matches!(x.as_str(), "runtime" | "schema" | "sqlite" | "pipeline"));
        (LOGS.contains(&last.as_str()), DATA.contains(&last.as_str()) || size::by_name(t).level == Level::Many, few)
    };
    for (key, t) in &base.tables {
        let (log, data, few) = name(key);
        // Read with its key: one row for each thing that key names, however it is called.
        let per = if t.cols.is_empty() { None } else { one_per(t) };
        let mut from: Option<(f64, String)> = None;
        let mut only_seeds = true;
        for (i, k) in added.get(key).into_iter().flatten() {
            let (file, a) = (&web.files[*i], &web.files[*i].asks[*k]);
            let f = web.id(*i, a.at.fun);
            let beat = web.runs(*i, &a.at);
            let path = beat.as_ref().map_or(vec![f], |b| b.path.clone());
            let seed = a.at.turns.iter().any(|t| t.level == Level::Fixed) || path.iter().chain([&f]).any(|p| seeds(&web.fun(*p).name)) || beat.as_ref().is_some_and(|b| b.when == When::Once && b.path.len() < 2);
            if seed {
                continue;
            }
            only_seeds = false;
            let by_event = beat.as_ref().is_some_and(|b| matches!(b.when, When::Message | When::Job | When::Timer(_)));
            let many = a.at.turns.iter().any(|t| t.level >= Level::Unknown);
            let kept_log = per.is_none() && (log || t.cols.iter().any(|c| c.primary && c.ty.starts_with("int") || c.ty.contains("serial")) && t.cols.iter().any(|c| dated(&c.name, t)) && !changed.contains(key) && !few);
            let rows = if few { 300.0 } else if kept_log { 100_000.0 } else if data || by_event || many { 10_000.0 } else { 1_000.0 };
            if from.as_ref().is_none_or(|(r, _)| rows > *r) {
                from = Some((rows, format!("`{}` gets a row at each `{}` ({}:{})", t.name, shown(web, f), file.path, a.at.line)));
            }
        }
        let g = match from {
            Some((rows, _)) if per.is_some() => Growth { rows: rows.min(1000.0), why: format!("one row per `{}`", per.as_deref().unwrap_or("")) },
            Some((rows, why)) => Growth { rows, why },
            None if per.is_some() => Growth { rows: 1000.0, why: format!("one row per `{}`", per.as_deref().unwrap_or("")) },
            None if few || only_seeds && added.contains_key(key) => Growth { rows: 50.0, why: String::new() },
            None if log => Growth { rows: 100_000.0, why: format!("`{}` is named like a journal", t.name) },
            None if data => Growth { rows: 10_000.0, why: format!("`{}` is named like data that users add", t.name) },
            None => Growth { rows: 300.0, why: String::new() },
        };
        out.insert(key.clone(), g);
    }
    // What hangs on something that grows grows with it.
    for _ in 0..3 {
        for (key, t) in &base.tables {
            let (_, _, few) = name(key);
            let here = out[key].rows;
            if few || !t.cols.is_empty() && one_per(t).is_some() || !(1000.0..10_000.0).contains(&here) {
                continue;
            }
            let over = t.cols.iter().filter_map(|c| c.refers.clone().or_else(|| c.name.to_ascii_lowercase().strip_suffix("_id").map(str::to_owned))).find_map(|r| [r.clone(), format!("{r}s"), format!("{r}es")].into_iter().map(|n| n.to_ascii_lowercase()).find(|n| n != key && out.get(n).is_some_and(|g| g.rows >= 10_000.0)));
            // A row for each owner, not several.
            let single = |c: &str| t.indexes.iter().any(|i| i.unique && i.on.len() == 1 && crate::base::alike(&i.on[0].text, c));
            let over = over.filter(|o| !t.cols.iter().any(|c| c.name.to_ascii_lowercase().strip_suffix("_id").is_some_and(|b| o.starts_with(b)) && single(&c.name)));
            if let (Some(o), Some(g)) = (over, out.get_mut(key)) {
                g.rows = 10_000.0;
                g.why = format!("{}, several for one of `{o}`", g.why);
            }
        }
    }
    out
}

fn shown(web: &Web, f: usize) -> String {
    let n = web.name(f);
    if n.is_empty() { "run".into() } else { n }
}

/// The schema of the project, from all its files in order.
pub fn schema(files: &[File]) -> Base {
    use crate::base::Engine;
    let mut base = Base::default();
    let count = |e: Engine| files.iter().filter(|f| f.engine == e).count();
    let most = [Engine::Sqlite, Engine::Postgres, Engine::Mysql].into_iter().max_by_key(|e| count(*e)).filter(|e| count(*e) > 0);
    base.engine = most.unwrap_or_default();
    // Types only this base writes, in a table of the project.
    let postgres = files.iter().any(|f| {
        f.engine == Engine::Postgres
            || f.defines.iter().any(|(d, _)| matches!(d, Define::Table { cols, .. } if cols.iter().any(|c| matches!(c.ty.as_str(), "serial" | "bigserial" | "timestamptz" | "jsonb"))))
    });
    if postgres {
        base.engine = Engine::Postgres;
    }
    // A file that says the whole schema makes the steps that led to it useless.
    let whole = |p: &str| p.ends_with("schema.rb") || p.ends_with("structure.sql") || p.ends_with(".prisma");
    let told = files.iter().any(|f| whole(&f.path) && !f.defines.is_empty());
    for f in files.iter().filter(|f| !told || whole(&f.path) || !f.path.contains("migrat")) {
        for (d, at) in &f.defines {
            base.define(d.clone(), &f.path, at.line);
        }
    }
    base
}
