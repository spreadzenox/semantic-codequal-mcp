//! What is whole and what repeats it, brought together: a file, a folder or a
//! table read from end to end by a timer, a frame, a request, or for each
//! element of a list.
use super::alerts::{list, round, All, Alert, Place};
use super::cost::Costs;
use super::facts::At;
use super::link::Beat;
use super::starts::When;
use super::stores::Stores;
use super::work::Work;
use crate::base::sql::Verb;
use crate::gain::told;
use crate::size::{short, Level};
use std::collections::BTreeMap;

/// Elements of a loop, when nothing says more.
const SOME: f64 = 100.0;

/// Something whole, where it is read.
struct Whole {
    file: usize,
    at: At,
    ms: f64,
    what: String,
    grows: String,
    fix: String,
    key: String,
    rows: bool,
}

/// Folders that come with the program and hold a handful of files.
const SHIPPED: &[&str] = &["prompt", "prompts", "template", "templates", "static", "migration", "migrations", "locale", "locales", "asset", "assets", "plugin", "plugins", "schema", "schemas", "fixture", "fixtures"];

/// Words of what is done by hand: installing, moving data in and out, repairing.
pub(super) const SELDOM: &[&str] = &["admin", "setup", "install", "installer", "migrate", "migration", "migrations", "seed", "seeds", "demo", "sample", "samples", "import", "importer", "export", "exporter", "backup", "backups", "restore", "reset", "debug", "diagnostic", "diagnostics", "repair", "onboarding", "wizard", "upgrade"];

/// Is it named like something that a person does by hand, once in a while?
pub fn seldom(name: &str) -> bool {
    crate::size::words(name).iter().any(|w| SELDOM.contains(&w.as_str()))
}

/// A loop over something short is named; a longer sentence is not fit to show.
fn each(over: &str) -> String {
    if !crate::size::number(over) && over.len() <= 40 && over.chars().all(|c| c.is_alphanumeric() || "_.$@()".contains(c)) {
        format!("For each of `{over}`")
    } else {
        "At each turn of the loop".into()
    }
}

/// A request that changes something: a person asked for it, now and then.
pub(super) fn changes(b: &Beat) -> bool {
    let (verb, rest) = b.said.split_once(' ').unwrap_or((&b.said, &b.said));
    let name = rest.rsplit(['.', '#', ':']).next().unwrap_or(rest);
    b.when == When::Request && (matches!(verb, "POST" | "PUT" | "PATCH" | "DELETE") || crate::size::words(name).first().is_some_and(|w| ["create", "update", "delete", "remove", "add", "save", "purge", "import", "export", "upload", "destroy", "store", "start", "stop", "run"].contains(&w.as_str())))
}

/// Would somebody feel it, or pay for it all day?
fn felt(b: &Beat, ms: f64) -> bool {
    match b.when {
        When::Frame | When::FrameOnce | When::FrameWhile => ms >= 0.2,
        When::Input => ms >= 1.0,
        When::Render => ms >= 2.0,
        When::Timer(s) => s <= 60.0 && ms >= 5.0,
        When::Request | When::Message => ms >= 10.0,
        When::Job | When::Act | When::Open | When::Once => false,
    }
}

impl All<'_> {
    pub(super) fn often(&self, stores: &Stores) -> Vec<Alert> {
        let mut all: Vec<Whole> = Vec::new();
        for (_, t, (file, at)) in stores.read(self.web) {
            let path = short(&t.spot.text);
            all.push(Whole {
                file: *file,
                at: at.clone(),
                ms: t.ms(),
                what: format!("The whole of `{path}` is read and parsed again"),
                grows: format!("the program writes `{path}`: it grows with what is kept there"),
                fix: if t.page { "Keep the parsed value in memory, and change it there when it is written.".into() } else { "Keep the parsed content in memory, and read the file again only when its date has changed.".into() },
                key: format!("{:?}", t.key()),
                rows: false,
            });
        }
        for (i, file) in self.web.files.iter().enumerate() {
            for c in &file.costly {
                let (what, grows, fix) = match c.work {
                    Work::WalkFiles if !crate::size::words(&c.text).iter().any(|w| SHIPPED.contains(&w.as_str())) => ("goes through a folder and all those below", "the number of files", "Keep the list, and go through the folder again only when a watcher or a longer timer says so."),
                    // A text that came with the request is another one each time.
                    Work::ParseYaml if file.costly.iter().any(|r| r.work == Work::ReadFile && r.at.fun == c.at.fun) => ("parses the same text", "the length of the file", "Parse it once and keep the result until the file changes."),
                    Work::Spawn if c.fixed => ("starts another program", "a process costs 5 to 50 ms, whatever it does", "Ask less often, keep the answer for a while, or use a library that does not start a program."),
                    Work::Copy if self.state(c.text.as_str()) => ("copies a whole object", "the size of what the program keeps", "Copy or write only what changed, and not at each step."),
                    _ => continue,
                };
                let ms = if c.work == Work::Copy { 1.0 } else { c.work.cost() };
                all.push(Whole { file: i, at: c.at.clone(), ms, what: format!("`{}` {what} again", c.text), grows: grows.into(), fix: fix.to_owned(), key: format!("{i}:{}", c.at.line), rows: false });
            }
            for a in file.asks.iter().filter(|a| a.said.verb == Verb::Select) {
                let [block] = &a.said.blocks[..] else { continue };
                let plain = block.from.len() == 1 && block.cond.is_empty() && block.limit.is_none() && !block.open && !block.totals && block.group.is_empty();
                let Some((t, g)) = block.from.first().and_then(|f| self.base.table(&f.name)).and_then(|t| Some((t, self.growth.get(&t.name.to_ascii_lowercase())?))) else { continue };
                if !plain || g.why.is_empty() || g.rows < 10_000.0 {
                    continue;
                }
                all.push(Whole {
                    file: i,
                    at: a.at.clone(),
                    ms: g.rows * 0.002,
                    what: format!("Every row of `{}` is read again", t.name),
                    grows: g.why.clone(),
                    fix: if a.all { super::page::rows_fix(a) } else { "Ask only for the rows that changed or are shown: a `WHERE`, a `LIMIT`, or a count kept aside.".into() },
                    key: t.name.clone(),
                    rows: true,
                });
            }
        }
        let mut by: BTreeMap<String, Vec<(f64, Beat, Whole)>> = BTreeMap::new();
        for w in all {
            if w.at.once || w.at.term || w.at.rare || !self.visible(w.file) || crate::size::aside(&self.web.files[w.file].path) || self.dated(w.file, &w.at) {
                continue;
            }
            let Some(b) = self.web.runs(w.file, &w.at).filter(|b| felt(b, w.ms) && !changes(b) && !self.byhand(b) && !self.remembered(b)) else { continue };
            // A page that lists a table is `all-rows`, told when the table is long.
            if w.rows && b.when == When::Request {
                continue;
            }
            by.entry(w.key.clone()).or_default().push((b.rate.min(60.0) * w.ms, b, w));
        }
        by.into_values().map(|mut same| {
            same.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.file.cmp(&b.2.file)).then(a.2.at.line.cmp(&b.2.at.line)));
            let places: Vec<Place> = same.iter().take(6).map(|s| self.place(s.2.file, &s.2.at)).collect();
            let (weight, b, w) = same.swap_remove(0);
            Alert { kind: "whole", places, what: w.what, when: self.when(Some(&b)), grows: w.grows, gain: format!("about {} each time → nothing while it did not change", told(w.ms)), fix: w.fix, weight }
        }).collect()
    }

    /// A copy of what the program holds, not of a small answer.
    fn state(&self, text: &str) -> bool {
        let inner = text.split_once('(').map_or("", |x| x.1).trim_end_matches(')');
        let first = inner.split(',').next().unwrap_or("").trim();
        ["this.", "self.", "state", "store", "history", "game", "document", "doc.", "world", "scene"].iter().any(|w| first.starts_with(w)) && !first.contains('(')
    }

    /// Looks at the date of the file first.
    pub(super) fn dated(&self, file: usize, at: &At) -> bool {
        self.web.files[file].sites.iter().any(|s| s.at.fun == at.fun && matches!(s.name.as_str(), "stat" | "statSync" | "lstat" | "getmtime" | "lastModified" | "ModTime" | "GetLastWriteTimeUtc" | "GetLastWriteTime" | "metadata" | "getLastModifiedTime"))
    }

    /// On a path that a person starts by hand, once in a while.
    pub(super) fn byhand(&self, b: &Beat) -> bool {
        seldom(&b.said) || b.path.iter().any(|f| seldom(&self.web.fun(*f).full) || seldom(self.web.path(*f)))
    }

    /// The answer of a function on the way is kept, or its work is done once.
    /// An answer let go by age is asked again: it does not remember here.
    pub(super) fn remembered(&self, b: &Beat) -> bool {
        b.path.iter().any(|f| { let fun = self.web.fun(*f); fun.once || fun.kept && !fun.aged })
    }

    /// A store read, changed and written again for each element.
    pub(super) fn rewritten(&self, stores: &Stores, c: &Costs) -> Vec<Alert> {
        let mut best: BTreeMap<String, Vec<Alert>> = BTreeMap::new();
        for e in &self.web.edges {
            let (file, _) = self.web.place(e.from);
            let at = self.web.at(e);
            let Some(turn) = at.turns.iter().find(|t| !t.over.is_empty()) else { continue };
            // Three constants, an enum, the pages of a form are no list that grows.
            if c.size(e.from, turn.level, &turn.why, &turn.like).0 < Level::Many || at.once || at.term || at.rare || !self.visible(file) || crate::size::aside(&self.web.files[file].path) {
                continue;
            }
            for t in stores.given(self.web, e).into_iter().filter(|t| t.reads && t.writes && stores.grows(self.web, t)) {
                let path = short(&t.spot.text);
                let mut places = vec![self.place(file, at)];
                if let Some((f, a)) = &t.seat {
                    let p = self.place(*f, a);
                    if (&p.path, p.line) != (&places[0].path, places[0].line) {
                        places.push(p);
                    }
                }
                let Some(b) = self.web.runs(file, at).filter(|b| b.when != When::Once && !self.byhand(b)) else { continue };
                let ms = t.ms() * 1.3;
                let a = Alert {
                    kind: "rewrite",
                    places,
                    what: format!("{}, {} reads, changes and writes again the whole of `{path}`", each(&turn.over), list(&[self.name(e.to)])),
                    when: self.when(Some(&Beat { loops: Vec::new(), ..b.clone() })),
                    grows: format!("twice more elements, four times more work: `{path}` grows with them"),
                    gain: format!("for {} elements, about {} → {}", round(SOME), told(SOME * ms), told(ms)),
                    fix: format!("Read `{path}` once before the loop, change it in memory, and write it once after."),
                    weight: b.when.rate() * SOME * ms,
                };
                best.entry(format!("{:?}", t.key())).or_default().push(a);
            }
        }
        best.into_values().map(|mut all| {
            all.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| (&a.places[0].path, a.places[0].line).cmp(&(&b.places[0].path, b.places[0].line))));
            let mut first = all.remove(0);
            for p in all.into_iter().flat_map(|a| a.places) {
                if first.places.len() < 6 && !first.places.iter().any(|x| (&x.path, x.line) == (&p.path, p.line)) {
                    first.places.push(p);
                }
            }
            first
        }).collect()
    }
}
