//! Is a true cost worth an interruption? A reader who did not ask wants only
//! what a maintainer would change today: many rows for sure, nothing left in
//! the turn that costs as much, and code that somebody waits for.
use crate::facts::Cx;
use crate::find::{Cand, WRITES};
use crate::io;
use crate::size::{words, Level};
use crate::trips::hanging;
use sci_uast::{Kind, NodeId};
use std::collections::HashSet;

/// Work that leaves the process, or puts work in a queue.
const AWAY: &[&str] = &[
    "dispatch", "notify", "queue", "enqueue", "delay", "publish", "disk", "storage", "upload", "download", "send", "fetch", "request", "mail", "email", "http", "client", "render", "exec", "subprocess", "sleep", "lock", "redis", "cache", "refresh", "sync", "import", "export", "process", "handle",
    "perform", "calculate", "generate", "rebuild", "recalculate",
];

/// Code that turns rows into what somebody reads: as many as the page, the
/// file or the report has.
const SHOWS: &[&str] = &[
    "transformer", "transformers", "serializer", "serializers", "presenter", "resource", "exporter", "export", "report", "reports", "listing", "datatable", "table", "loader", "index", "list", "lister", "feed", "csv", "dashboard", "summary", "overview", "stats", "statistics",
];

/// Why it is told only when asked for.
pub fn quiet(cx: &Cx, c: &Cand, all: &[Cand]) -> Option<String> {
    let trip = crate::trips_of(c.what);
    let t = cx.t;
    let home = cx.home(c.at);
    let class = cx.above(c.at).find(|n| cx.kind(*n) == Kind::Class).map_or("", |n| t.name(n));
    let named: Vec<String> = words(class).into_iter().chain(words(t.name(home))).collect();
    let said = |list: &[&str]| named.iter().any(|w| list.contains(&w.as_str()));
    let shows = trip && said(SHOWS) && !said(&["save", "update", "create", "store", "set", "add", "delete", "remove", "sync"]);
    if let Some(s) = c.sizes.iter().find(|s| s.level < if shows && !s.part { Level::Many } else { Level::Data }) {
        return Some(format!("nothing sure says it is large: {:?} {}", s.level, s.why));
    }
    let same: HashSet<NodeId> = all.iter().filter(|o| crate::trips_of(o.what) && o.minor.is_none()).map(|o| o.at).collect();
    let known = cx.project;
    let costs = |n: NodeId| {
        if t.subtree(c.at).contains(&n) || t.subtree(n).contains(&c.at) || same.contains(&n) {
            return false;
        }
        if io::query(cx, n).is_some() || hanging(cx, n).is_some() {
            return true;
        }
        let Some(call) = cx.called(n) else { return false };
        let w = words(call.name);
        call.recv.is_some() && WRITES.contains(&call.name)
            || known.is_some_and(|p| p.busy.contains(call.name) || w.len() > 1 && p.asks.get(call.name).is_some_and(|a| a.is_some()))
            || w.iter().any(|w| AWAY.contains(&w.as_str()))
            || call.recv.is_some_and(|r| cx.called(r).is_none() && words(cx.text(r)).last().is_some_and(|w| AWAY.contains(&w.as_str())))
    };
    if let Some(n) = c.turn.body.iter().flat_map(|b| b.clone()).find(|n| cx.kind(*n) == Kind::Call && costs(*n)) {
        return Some(format!("the turn also costs `{}`", crate::size::short(cx.text(n))));
    }
    if !trip && c.turn.body.iter().flat_map(|b| b.clone()).any(|n| cx.kind(n) == Kind::Unary && cx.text(n).starts_with("await ")) {
        return Some("the turn waits for something else".into());
    }
    words(t.name(home)).iter().any(|w| SELDOM.contains(&w.as_str())).then(|| "seldom run".into())
}

const SELDOM: &[&str] = &["populate", "seed", "merge", "backfill", "migrate", "migration", "install", "setup", "upgrade", "cleanup", "purge", "repair", "fix", "rebuild", "warm", "bootstrap", "reindex", "prune", "import", "restore", "teardown", "uninstall", "destroy"];

/// Code nobody waits for: a command, a job of the night, a build.
pub fn seldom(path: &str) -> bool {
    let p = path.replace('\\', "/");
    let mut parts: Vec<&str> = p.split('/').collect();
    let file = parts.pop().unwrap_or("");
    const DIRS: &[&str] = &["command", "commands", "console", "cron", "crons", "cli", "cmd", "job", "jobs", "task", "tasks", "worker", "workers", "tools", "tooling", "dev", "devtools", "build", "maintenance", "upgrade", "upgrades", "importers", "importer", "imports", "import", "management", "bin", "hack", "install", "setup", "ops", "admin-scripts", "webpack", "vite", "ci"];
    let of = |s: &str| words(s).iter().any(|w| DIRS.contains(&w.as_str()) || SELDOM.contains(&w.as_str()));
    parts.iter().any(|d| of(d)) || of(file.split('.').next().unwrap_or("")) || file.contains(".config.") || file.contains("plugin.")
}
