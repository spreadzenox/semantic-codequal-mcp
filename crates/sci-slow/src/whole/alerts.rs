//! What a maintainer would change today, the most costly first.
use super::cost::Costs;
use super::facts::{At, HERE};
use super::link::{Beat, Web, F};
use super::starts::When;
use super::stores::Stores;
use super::tables::{self, Growth};
use super::work::Work;
use crate::base::plan::{self, Defeat, Need, Role, Way};
use crate::base::orm::Maker;
use crate::base::sql::{Define, Verb};
use crate::base::{Base, Engine, Table};
use crate::gain::told;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize)]
pub struct Place {
    pub path: String,
    pub line: u32,
    #[serde(rename = "in")]
    pub function: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Alert {
    pub kind: &'static str,
    /// The first is where to look, the others share the cause.
    pub places: Vec<Place>,
    pub what: String,
    /// What triggers it, how often, through which calls.
    pub when: String,
    /// What makes it worse with time, and how that is known.
    pub grows: String,
    pub gain: String,
    pub fix: String,
    /// Milliseconds lost in a second, roughly: ranks, never shown.
    pub weight: f64,
}

/// Every alert of the project, those of `shown` paths only.
pub fn alerts(web: &Web, shown: &dyn Fn(&str) -> bool) -> Vec<Alert> {
    let base = tables::schema(&web.files);
    let growth = tables::growth(web, &base);
    let a = All { web, base: &base, growth: &growth, shown };
    let mut out = a.indexes();
    out.extend(a.setup());
    out.extend(a.seeded());
    out.extend(a.per_element());
    out.extend(a.repeated());
    out.extend(a.doubled());
    let stores = Stores::new(web);
    let costs = Costs::new(web, &base, &stores);
    out.extend(a.rewritten(&stores, &costs));
    out.extend(a.page(&costs, &stores));
    // What another alert says of the same function says it better.
    let told: BTreeSet<(String, String)> = out.iter().filter(|x| x.kind != "index").flat_map(|x| &x.places).map(|p| (p.path.clone(), p.function.clone())).collect();
    out.extend(a.often(&stores).into_iter().filter(|x| !told.contains(&(x.places[0].path.clone(), x.places[0].function.clone()))));
    out.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| a.places[0].path.cmp(&b.places[0].path)).then(a.places[0].line.cmp(&b.places[0].line)));
    out
}

pub(super) struct All<'a> {
    pub(super) web: &'a Web,
    pub(super) base: &'a Base,
    pub(super) growth: &'a BTreeMap<String, Growth>,
    pub(super) shown: &'a dyn Fn(&str) -> bool,
}

/// One query that reads a table from end to end.
struct Whole {
    file: usize,
    ask: usize,
    want: Vec<Need>,
    defeats: Vec<Defeat>,
    rate: f64,
    /// Milliseconds of one reading.
    ms: f64,
    beat: Beat,
}

pub fn list(names: &[String]) -> String {
    let q: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match &q[..] {
        [] => String::new(),
        [one] => one.clone(),
        [all @ .., last] => format!("{} and {last}", all.join(", ")),
    }
}

fn every(s: f64) -> String {
    match s {
        s if s <= 0.0 => "at each turn of a loop that never ends".into(),
        s if s < 1.0 => format!("every {} ms", (s * 1000.0).round()),
        s if s < 120.0 => format!("every {} s", (s * 10.0).round() / 10.0),
        s if s < 7200.0 => format!("every {} min", (s / 60.0).round()),
        s if s < 172_800.0 => format!("every {} h", (s / 3600.0).round()),
        s => format!("every {} days", (s / 86_400.0).round()),
    }
}

/// A count of rows, as `round` writes it, with its noun.
fn rows(n: f64) -> String {
    let said = round(n);
    if said == "1" { "1 row".to_owned() } else { format!("{said} rows") }
}

pub fn round(n: f64) -> String {
    let s = format!("{n:.0}");
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl All<'_> {
    pub(super) fn name(&self, f: F) -> String {
        let n = self.web.name(f);
        if n.is_empty() { self.web.path(f).rsplit('/').next().unwrap_or("").to_owned() } else { n }
    }

    pub(super) fn place(&self, file: usize, at: &At) -> Place {
        let f = self.web.id(file, at.fun);
        Place { path: self.web.files[file].path.clone(), line: at.line, function: if at.fun == 0 { String::new() } else { self.name(f) } }
    }

    /// `every 2 s, for each open client (stream_page → open_db)`.
    pub(super) fn when(&self, beat: Option<&Beat>) -> String {
        let Some(b) = beat else { return "nothing in the project shows what calls it".into() };
        let first = b.path[0];
        let mut said = match b.when {
            When::Timer(s) => every(s),
            When::Frame => "at each frame, 60 times a second".into(),
            When::FrameWhile => if b.said.is_empty() { "at each frame while it goes on".into() } else if let Some(base) = b.said.strip_suffix(" does not hold") { format!("at each frame while `{}` does not hold", crate::size::short(base)) } else { format!("at each frame while `{}` holds", crate::size::short(&b.said)) },
            When::FrameOnce => format!("at most once a frame, while `{}` goes on", b.said),
            When::Input => format!("at each `{}`, tens of times a second", b.said),
            When::Render => format!("at each render of `{}`", b.said),
            When::Request => if b.said.is_empty() || b.said == "a request" { "at each request".to_owned() } else { format!("at each request ({})", b.said) },
            When::Message => if b.said.starts_with("each ") { format!("at {}", b.said) } else { format!("at each {}", b.said) },
            When::Job => format!("at each job (`{}`)", b.said),
            When::Act => format!("at each `{}`", b.said),
            When::Open => format!("at each opening of `{}`", b.said),
            When::Once => "once per run".into(),
        };
        if b.paced && self.streams(first) {
            said += " for each open client";
        }
        let (mut last, mut seen) = (String::new(), 0);
        let mut loops = Vec::new();
        for (f, over, stops) in &b.loops {
            if !loops.contains(&(*f, over, *stops)) {
                loops.push((*f, over, *stops));
            }
        }
        let (mut turn, mut stopped) = (false, false);
        for (_, over, stops) in loops.iter().take(2) {
            if crate::size::number(over) {
                if !turn {
                    said += ", at each turn of a loop";
                    turn = true;
                }
                if *stops && !stopped {
                    said += " until one stops it";
                    stopped = true;
                }
            } else if *stops {
                said += &format!(", for each of `{}` until one stops it", super::facts::over_base(over));
            } else {
                said += &format!(", for each of `{over}`");
            }
        }
        let mut path: Vec<String> = Vec::new();
        for f in &b.path {
            let n = self.name(*f);
            if n != last {
                path.push(n.clone());
                seen += 1;
            }
            last = n;
        }
        if seen > 6 {
            path.splice(3..seen - 2, ["…".to_owned()]);
        }
        if path.len() > 1 {
            said += &format!(" ({})", path.join(" → "));
        }
        said
    }

    /// Is this function run by a request of its own, that stays open?
    fn streams(&self, f: F) -> bool {
        self.web.beats[f].as_ref().is_some_and(|b| b.when == When::Request)
    }

    pub(super) fn visible(&self, file: usize) -> bool {
        (self.shown)(&self.web.files[file].path)
    }

    // ---- the database -------------------------------------------------------

    fn whole(&self) -> BTreeMap<String, Vec<Whole>> {
        let mut out: BTreeMap<String, Vec<Whole>> = BTreeMap::new();
        for (i, file) in self.web.files.iter().enumerate() {
            for (k, a) in file.asks.iter().enumerate() {
                let Some(beat) = self.web.runs(i, &a.at).filter(|_| !crate::size::aside(&file.path)) else { continue };
                let once = beat.when == When::Once;
                // Run by hand or by a scheduler: only what is asked again and again in one run.
                let many = beat.rate / beat.when.rate();
                if once && many < 5.0 {
                    continue;
                }
                let mut seen: Vec<Vec<Need>> = Vec::new();
                for r in plan::reads(&a.said, self.base) {
                    let key = r.table.to_ascii_lowercase();
                    let Some(g) = self.growth.get(&key) else { continue };
                    let block = &a.said.blocks[r.block];
                    // Rows in the order asked, until there are enough.
                    let stops = r.way == Way::Walk && r.want.iter().all(|n| n.role == Role::Order);
                    if !matches!(r.way, Way::Scan | Way::Walk) || stops || block.open || seen.contains(&r.want) {
                        continue;
                    }
                    // Sorting a few thousand rows is nothing, however often.
                    if g.rows < 100_000.0 && !r.want.is_empty() && r.want.iter().all(|n| n.role == Role::Order) {
                        continue;
                    }
                    seen.push(r.want.clone());
                    // Microseconds per row, timed with SQLite on short rows.
                    let slow = if r.want.iter().any(|n| !n.plain) { 0.6 } else if r.defeats.is_empty() { 0.1 } else { 0.2 };
                    let mut ms = g.rows * slow / 1000.0;
                    if r.way == Way::Walk {
                        ms *= 0.3;
                    }
                    // An index on a few values still leaves many rows to read.
                    if r.want.iter().filter(|n| n.role == Role::Eq).all(|n| n.few) && !r.want.iter().any(|n| n.role != Role::Eq) {
                        ms *= 0.2;
                    }
                    if once && ms * many < 100.0 {
                        continue;
                    }
                    // A page of figures opened now and then may take its millisecond; a lookup, a timer or a loop may not.
                    let lookup = r.want.first().is_some_and(|n| n.role == Role::Eq && !n.few);
                    let often = matches!(beat.when, When::Timer(s) if s <= 300.0) || matches!(beat.when, When::Frame | When::FrameOnce | When::FrameWhile | When::Input) || many >= 5.0 || r.again;
                    if !lookup && !often && g.rows < 100_000.0 {
                        continue;
                    }
                    let rate = beat.rate * if r.again { 10.0 } else { 1.0 };
                    out.entry(key).or_default().push(Whole { file: i, ask: k, want: r.want, defeats: r.defeats, rate, ms, beat: beat.clone() });
                }
            }
        }
        out
    }

    fn indexes(&self) -> Vec<Alert> {
        let mut out = Vec::new();
        for (key, mut all) in self.whole() {
            let (Some(t), Some(g)) = (self.base.table(&key), self.growth.get(&key)) else { continue };
            all.sort_by(|a, b| (b.rate * b.ms).total_cmp(&(a.rate * a.ms)));
            all.retain(|w| w.ms >= 0.5 && self.visible(w.file));
            if t.special.is_some() {
                out.extend(self.by_text(t, g, &all));
                continue;
            }
            if g.why.is_empty() {
                continue;
            }
            let mut chosen: Vec<(Vec<Need>, f64)> = Vec::new();
            let mut served: Vec<&Whole> = Vec::new();
            for w in all.iter().filter(|w| !w.want.is_empty()) {
                let eq: BTreeSet<String> = w.want.iter().filter(|n| n.role == Role::Eq).map(|n| n.text.to_ascii_lowercase()).collect();
                let fits = |c: &Vec<Need>| {
                    let first = &c[0];
                    let mine = eq.contains(&first.text.to_ascii_lowercase()) || eq.is_empty() && w.want[0].text.eq_ignore_ascii_case(&first.text);
                    mine && (!first.few || c.get(1).is_none_or(|s| eq.contains(&s.text.to_ascii_lowercase()) || w.want.last().is_some_and(|l| l.text.eq_ignore_ascii_case(&s.text))))
                };
                if let Some((_, sum)) = chosen.iter_mut().find(|(c, _)| fits(c)) {
                    *sum += w.rate * w.ms;
                } else {
                    chosen.push((w.want.clone(), w.rate * w.ms));
                }
                served.push(w);
            }
            let weight: f64 = served.iter().map(|w| w.rate * w.ms).sum();
            chosen.sort_by(|a, b| b.1.total_cmp(&a.1));
            chosen.truncate(3);
            chosen.retain(|c| c.1 * 20.0 >= weight);
            let Some(top) = served.first().copied() else { continue };
            let columns: Vec<String> = chosen.iter().map(|(c, _)| c[0].text.clone()).collect();
            let days: BTreeSet<&String> = served.iter().flat_map(|w| &w.defeats).filter_map(|d| if let Defeat::Day(c, _) = d { Some(c) } else { None }).filter(|c| chosen.iter().any(|(n, _)| n.iter().any(|n| n.text == **c))).collect();
            let mut fix: String = chosen.iter().map(|(c, _)| self.create(t, c)).collect::<Vec<_>>().join(" ");
            for c in days {
                fix += &format!(" Then ask for a day with `{c} >= ? AND {c} < ?`: no index helps `LIKE` or a function around `{c}`.");
            }
            let n = served.iter().map(|w| (w.file, w.ask)).collect::<BTreeSet<_>>().len();
            let what = format!("{} the whole table `{}`: no index starts with {}", if n == 1 { "This query reads".into() } else { format!("{n} queries read") }, t.name, list(&columns));
            let mut places: Vec<Place> = Vec::new();
            for w in &served {
                let p = self.place(w.file, &self.web.files[w.file].asks[w.ask].at);
                if places.len() < 8 && !places.iter().any(|q| q.path == p.path && q.line == p.line) {
                    places.push(p);
                }
            }
            places.push(Place { path: t.path.clone(), line: t.line, function: t.name.clone() });
            out.push(Alert { kind: "index", places, what, when: self.when(Some(&top.beat)), grows: g.why.clone(), gain: format!("with {}, about {} → under 0.1 ms each time", rows(g.rows), told(top.ms)), fix, weight });
        }
        out
    }

    /// A full text table has no index on its columns: one filter reads it all.
    fn by_text(&self, t: &Table, g: &Growth, all: &[Whole]) -> Option<Alert> {
        let looped = |w: &&Whole| !w.beat.loops.is_empty();
        let w = all.iter().find(looped)?;
        let on = w.want.first().map_or("a column".into(), |n| format!("`{}`", n.text));
        let ask = &self.web.files[w.file].asks[w.ask];
        Some(Alert {
            kind: "index",
            places: vec![self.place(w.file, &ask.at), Place { path: t.path.clone(), line: t.line, function: t.name.clone() }],
            what: format!("Each time, the whole full-text table `{}` is read to filter on {on}: such a table has no index on its columns", t.name),
            when: self.when(Some(&w.beat)),
            grows: if g.why.is_empty() { format!("one row more in `{}` makes every turn longer: the loop costs the square of the rows", t.name) } else { g.why.clone() },
            gain: format!("with {}, about {} → under 0.1 ms each time", rows(g.rows), told(w.ms)),
            fix: format!("Keep the `rowid` of each text in an ordinary table with an index, and filter `{}` by `rowid`.", t.name),
            weight: w.rate * w.ms,
        })
    }

    /// Rows that the program itself holds, written again at each reading.
    fn seeded(&self) -> Vec<Alert> {
        let mut out: Vec<Alert> = Vec::new();
        for (i, file) in self.web.files.iter().enumerate() {
            for a in &file.asks {
                let f = self.web.id(i, a.at.fun);
                let own = |l: crate::size::Level| l <= crate::size::Level::Few;
                let fixed = !a.at.turns.is_empty() && a.at.turns.iter().all(|t| own(t.level));
                if !matches!(a.said.verb, Verb::Upsert | Verb::Insert) || !fixed || a.at.fun == 0 || a.at.once || a.at.tested || !tables::seeds(&self.web.fun(f).name) || !self.visible(i) {
                    continue;
                }
                let Some(b) = self.web.beats[f].as_ref().filter(|b| !matches!(b.when, When::Once | When::Act) && !self.guarded(b)) else { continue };
                // Those that open the base are told of with the schema.
                let direct: Vec<_> = self.web.into[f].iter().map(|e| &self.web.edges[*e as usize]).filter(|e| !self.web.at(e).once && !tables::seeds(&self.web.fun(e.from).name) && self.web.fun(e.from).node != 0).collect();
                if direct.is_empty() || out.iter().any(|o| o.places[0].path == file.path && o.places[0].line == self.web.fun(f).line) {
                    continue;
                }
                let mut places = vec![Place { path: file.path.clone(), line: self.web.fun(f).line, function: self.name(f) }];
                places.extend(direct.iter().take(4).map(|e| self.place(e.file as usize, self.web.at(e))));
                out.push(Alert {
                    kind: "setup",
                    places,
                    what: format!("`{}` writes again the rows that the program already holds, each time `{}` runs", self.name(f), self.name(direct[0].from)),
                    when: self.when(Some(b)),
                    grows: "each write takes the lock of the base, for what is only read".into(),
                    gain: "about 1 to 5 ms and a lock → nothing each time".into(),
                    fix: format!("Call `{}` once when the program starts.", self.name(f)),
                    weight: b.rate * 2.0,
                });
            }
        }
        out
    }

    fn create(&self, t: &Table, on: &[Need]) -> String {
        let quote = |n: &Need| match (n.plain, self.base.engine) {
            (false, Engine::Mysql) => format!("({})", n.text),
            (true, Engine::Postgres | Engine::Unknown) if n.text.chars().any(char::is_uppercase) => format!("\"{}\"", n.text),
            _ => n.text.clone(),
        };
        // The column as its table spells it.
        let on: Vec<Need> = on.iter().map(|n| Need { text: t.col(&n.text).filter(|_| n.plain).map_or(n.text.clone(), |c| c.name.clone()), ..n.clone() }).collect();
        let names = |q: &str| on.iter().map(|n| format!("{q}{}{q}", n.text)).collect::<Vec<_>>().join(", ");
        let short: Vec<String> = on.iter().take(2).map(|n| n.text.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect::<String>().split('_').filter(|w| !w.is_empty()).take(3).collect::<Vec<_>>().join("_")).collect();
        let name = format!("idx_{}_{}", t.name.to_ascii_lowercase(), short.join("_"));
        let sql = format!("CREATE INDEX {name} ON {}({});", t.name, on.iter().map(quote).collect::<Vec<_>>().join(", "));
        if on.iter().any(|n| !n.plain) {
            return sql;
        }
        match t.maker {
            Maker::Sql => sql,
            Maker::Django => format!("Add `models.Index(fields=[{}])` to `Meta.indexes` of `{}`.", names("\"").replace("_id\"", "\""), t.name),
            Maker::SqlAlchemy => format!("Add `Index(\"{name}\", {})` to `__table_args__` of `{}`.", names("\""), t.name),
            Maker::Prisma => format!("Add `@@index([{}])` to the model `{}`.", names(""), t.name),
            Maker::Rails => format!("add_index :{}, [{}]", t.name, on.iter().map(|n| format!(":{}", n.text)).collect::<Vec<_>>().join(", ")),
            Maker::Laravel => format!("`$table->index([{}]);` on `{}`.", names("'"), t.name),
            Maker::Ef => format!("Add `[Index({})]` to `{}`.", on.iter().map(|n| format!("nameof({})", n.text)).collect::<Vec<_>>().join(", "), t.name),
            Maker::Gorm => format!("Give {} of `{}` the tag `gorm:\"index:{name}\"`.", list(&on.iter().map(|n| n.text.clone()).collect::<Vec<_>>()), t.name),
            Maker::TypeOrm => format!("Add `@Index([{}])` to the entity of `{}`.", names("'"), t.name),
            Maker::Drizzle => format!("Add `index('{name}').on({})` to `{}`.", on.iter().map(|n| format!("t.{}", n.text)).collect::<Vec<_>>().join(", "), t.name),
            Maker::Mongoose => format!("schema.index({{ {} }}) for `{}`.", on.iter().map(|n| format!("{}: 1", n.text)).collect::<Vec<_>>().join(", "), t.name),
        }
    }

    /// Whether its tables exist, asked again each time the base is opened.
    fn setup(&self) -> Vec<Alert> {
        let mut best: Option<(f64, usize, At, Beat)> = None;
        let (mut tables, mut indexes) = (0, 0);
        for (i, file) in self.web.files.iter().enumerate() {
            for (d, at) in &file.defines {
                // On a base where it exists, `IF NOT EXISTS` creates nothing.
                let index = match d {
                    Define::Table { cols, exists, .. } if *exists && !cols.is_empty() => false,
                    Define::Index { on, exists, .. } if *exists && !on.is_empty() => true,
                    _ => continue,
                };
                if at.fun == 0 {
                    continue;
                }
                let Some(b) = self.web.runs(i, at) else { continue };
                let repeated = matches!(b.when, When::Request | When::Message | When::Job | When::Timer(_)) || !b.loops.is_empty();
                if !repeated || at.once || at.tested || self.guarded(&b) {
                    continue;
                }
                if index { indexes += 1 } else { tables += 1 }
                if best.as_ref().is_none_or(|x| x.0 < b.rate) {
                    best = Some((b.rate, i, at.clone(), b));
                }
            }
        }
        let Some((rate, file, at, beat)) = best else { return Vec::new() };
        // The function that others call to get their connection.
        let opens = |f: F| {
            let (i, j) = self.web.place(f);
            self.web.files[i].costly.iter().any(|c| c.at.fun == j && matches!(c.work, Work::Open | Work::OpenLocal))
        };
        let door = beat.path.iter().copied().rev().find(|f| opens(*f)).or_else(|| beat.path.iter().copied().rev().find(|f| !self.web.fun(*f).constant)).unwrap_or(beat.path[0]);
        let (di, dj) = self.web.place(door);
        if !self.visible(di) && !self.visible(file) {
            return Vec::new();
        }
        // What the same way also writes.
        let mut writes = 0;
        let below = self.below(door, 5);
        for f in &below {
            let (i, j) = self.web.place(*f);
            writes += self.web.files[i].asks.iter().filter(|a| a.at.fun == j && a.said.verb != Verb::Select && !a.at.tested).count();
        }
        let callers = self.web.into[door].len();
        let start = self.web.beats[door].clone();
        let mut places = vec![Place { path: self.web.files[di].path.clone(), line: self.web.fun(door).line, function: self.name(door) }];
        if let Some(b) = &start {
            // Where it is opened again and again.
            if let Some(e) = self.web.into[door].iter().map(|e| &self.web.edges[*e as usize]).find(|e| b.path.len() > 1 && e.from == b.path[b.path.len() - 2]) {
                places.push(self.place(e.file as usize, self.web.at(e)));
            }
        }
        places.push(self.place(file, &at));
        let _ = dj;
        let ms = 5.0 + (tables + indexes) as f64 * 0.3 + writes as f64 * 0.3;
        let more = if writes > 0 { format!(" and runs {writes} statement{} that write", if writes == 1 { "" } else { "s" }) } else { String::new() };
        let what = if tables > 0 {
            format!("`{}` asks the base again whether its tables exist ({tables} table{}){more} each time it is called, from {callers} place{}", self.name(door), if tables == 1 { "" } else { "s" }, if callers == 1 { "" } else { "s" })
        } else {
            format!("`{}` asks the base again whether its indexes exist ({indexes} {}){more} each time it is called, from {callers} place{}", self.name(door), if indexes == 1 { "index" } else { "indexes" }, if callers == 1 { "" } else { "s" })
        };
        let grows = if writes > 0 {
            "the cost follows the number of requests and open pages; each write also takes the lock of the base"
        } else {
            "the cost follows the number of requests and open pages"
        };
        let fix = if self.base.engine == Engine::Sqlite {
            format!("Create and seed the schema once, when the program starts (or when `PRAGMA user_version` is old), and let `{}` only open the connection.", self.name(door))
        } else {
            format!("Create and seed the schema once, when the program starts, and let `{}` only open the connection.", self.name(door))
        };
        vec![Alert {
            kind: "setup",
            places,
            what,
            when: self.when(start.as_ref()),
            grows: grows.into(),
            gain: format!("about {} → under 1 ms each time", told(ms.max(5.0))),
            fix,
            weight: rate * ms,
        }]
    }

    /// A step of the way runs once, or after a test.
    fn guarded(&self, b: &Beat) -> bool {
        b.path.windows(2).any(|w| self.steps(w[0], w[1]).all(|at| at.once || at.tested && w[0] != b.path[0]))
    }

    /// A step of the way is taken once only, for it sets the flag it asks.
    pub(super) fn settled(&self, b: &Beat) -> bool {
        b.path.windows(2).any(|w| {
            let mut steps = self.steps(w[0], w[1]).peekable();
            steps.peek().is_some() && steps.all(|at| at.settled)
        })
    }

    /// Where `from` calls `to`.
    fn steps(&self, from: F, to: F) -> impl Iterator<Item = &At> + '_ {
        self.web.out[from].iter().map(|e| &self.web.edges[*e as usize]).filter(move |e| e.to == to).map(|e| self.web.at(e))
    }

    /// The functions that a run of `f` may run, itself included.
    pub(super) fn below(&self, f: F, depth: u32) -> Vec<F> {
        let (mut out, mut last) = (vec![f], vec![f]);
        for _ in 0..depth {
            let mut next = Vec::new();
            for g in last {
                for e in &self.web.out[g] {
                    let e = &self.web.edges[*e as usize];
                    if !out.contains(&e.to) && !self.web.at(e).once && out.len() < 400 {
                        out.push(e.to);
                        next.push(e.to);
                    }
                }
            }
            last = next;
        }
        out
    }

    // ---- one trip per element -----------------------------------------------

    fn per_element(&self) -> Vec<Alert> {
        let mut out: Vec<Alert> = Vec::new();
        let far = self.base.engine != Engine::Sqlite;
        for (i, file) in self.web.files.iter().enumerate() {
            let costly = file.costly.iter().filter(|c| matches!(c.work, Work::Connect | Work::Spawn | Work::Open)).map(|c| (&c.at, c.work.cost(), &c.text, false, c.fixed || c.work != Work::Spawn));
            // `seen.delete(name)` is a query only when `seen` is a table.
            let asks = file.asks.iter().filter(|a| far && (!a.orm || a.said.verb == Verb::Select || self.base.table(&a.said.into).is_some())).map(|a| (&a.at, 0.5, &a.text, true, true));
            for (at, cost, text, query, fixed) in costly.chain(asks) {
                let Some(b) = self.web.runs(i, at) else { continue };
                let once = b.when == When::Once;
                if once && (query || crate::size::aside(&file.path)) || at.once || at.term || at.rare || !self.visible(i) {
                    continue;
                }
                let Some((lf, over, _)) = b.loops.last().cloned() else { continue };
                // The loop as it is written, with what is known of its length.
                let (li, _) = self.web.place(lf);
                let turn = self.web.files[li].sites.iter().map(|s| &s.at).chain(self.web.files[li].asks.iter().map(|a| &a.at)).chain(self.web.files[li].costly.iter().map(|c| &c.at)).filter(|a| self.web.id(li, a.fun) == lf).flat_map(|a| a.turns.iter()).find(|t| t.over == over);
                let Some(turn) = turn else { continue };
                // A program started with something else each time is the work itself.
                if !query && cost < 100.0 && !fixed {
                    continue;
                }
                use crate::size::Level;
                if turn.level <= Level::Few || query && turn.level < Level::Data {
                    continue;
                }
                let n = if turn.level == Level::Unknown { 20.0 } else { turn.level.usual().min(200.0) };
                if n * cost < if once { 2000.0 } else { 50.0 } {
                    continue;
                }
                let line = self.web.files[li].sites.iter().find(|s| s.at.turns.iter().any(|t| t.node == turn.node)).map_or(self.web.fun(lf).line, |s| s.at.line);
                let head = Place { path: self.web.files[li].path.clone(), line, function: self.name(lf) };
                if out.iter().any(|a| a.places[0].path == head.path && a.places[0].line == head.line) {
                    continue;
                }
                let each_of = if crate::size::number(&over) { "at each turn of a loop".to_owned() } else if turn.stops { format!("for each of `{}` until one stops it", super::facts::over_base(&over)) } else { format!("for each of `{over}`") };
                let what = if query { format!("One query {each_of}: `{}`", crate::size::short(text)) } else { format!("`{text}` runs again {each_of}") };
                let fix = if query { "Ask for all of them in one query (`IN (…)`, a join or a `GROUP BY`) before the loop.".to_owned() } else { format!("Do `{text}` once before the loop and use it for every element.") };
                out.push(Alert { kind: "per-element", places: vec![head, self.place(i, at)], what, when: self.when(Some(&Beat { loops: Vec::new(), ..b.clone() })), grows: turn.why.clone(), gain: format!("for {} {}, about {} → {}", round(n), if round(n) == "1" { "element" } else { "elements" }, told(n * cost), told(cost)), fix, weight: b.rate * cost });
            }
        }
        out
    }

    // ---- costly and repeated ------------------------------------------------

    fn repeated(&self) -> Vec<Alert> {
        let mut out: Vec<Alert> = Vec::new();
        for (i, file) in self.web.files.iter().enumerate() {
            for c in &file.costly {
                if c.at.once || c.at.term || c.at.rare || !self.visible(i) || !matches!(c.work, Work::ReadFile | Work::ParseYaml | Work::Spawn | Work::ParseText) {
                    continue;
                }
                let Some(b) = self.web.runs(i, &c.at) else { continue };
                let often = match b.when {
                    When::Timer(s) => s <= 300.0,
                    When::Request | When::Render | When::Input | When::Frame | When::FrameOnce | When::FrameWhile => true,
                    _ => false,
                };
                // All files of a folder, not the one that is asked for.
                let files = c.at.turns.iter().any(|t| ["glob", "walk", "listdir", "scandir", "iterdir", "readdir", "GetFiles", "EnumerateFiles"].iter().any(|w| t.over.contains(w)));
                if !often || !files {
                    continue;
                }
                let ms = c.work.cost() * 200.0;
                if out.iter().any(|a| a.places[0].path == file.path && a.places[0].function == self.place(i, &c.at).function) {
                    continue;
                }
                let over = c.at.turns.iter().map(|t| t.over.clone()).next().unwrap_or_default();
                out.push(Alert {
                    kind: "repeated",
                    places: vec![self.place(i, &c.at)],
                    what: format!("Every file of `{over}` is read again (`{}`)", c.text),
                    when: self.when(Some(&b)),
                    grows: "the number of files".into(),
                    gain: format!("for 200 files, about {} → nothing between two changes", told(ms)),
                    fix: "Compute it once and keep it; compute again only when a file changed (its date, or the version deployed).".into(),
                    weight: b.rate.min(60.0) * ms / 100.0,
                });
            }
        }
        out
    }

    fn doubled(&self) -> Vec<Alert> {
        let mut out = Vec::new();
        for (i, file) in self.web.files.iter().enumerate() {
            for (at, text) in file.doubled.iter().filter(|_| self.visible(i)) {
                let f = self.web.id(i, at.fun);
                let beat = self.web.runs(i, at);
                let rate = beat.as_ref().map_or(0.01, |b| b.rate.min(100.0));
                out.push(Alert {
                    kind: "doubles",
                    places: vec![self.place(i, at)],
                    what: format!("`{}` calls itself twice for the same thing: `{text}`", self.name(f)),
                    when: self.when(beat.as_ref()),
                    grows: "the work doubles with each level of nesting: 32 times at 5 levels".into(),
                    gain: "each part is walked once".into(),
                    fix: format!("Keep the first answer of `{text}` in a variable and use it twice."),
                    weight: rate * 5.0,
                });
            }
        }
        let _ = HERE;
        out
    }
}
