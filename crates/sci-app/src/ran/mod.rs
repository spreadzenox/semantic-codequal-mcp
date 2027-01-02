//! `sci slow --run <command>`: the user's own command, with every statement
//! sent to SQLite counted, then once more with ten times the rows. What is
//! told was seen in these runs, never estimated.
mod against;
mod base;
mod index;
mod repeats;
mod world;

use sci_slow::whole::link::Web;
use sci_slow::whole::{seldom, tables::seeds};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use world::{Ran, World};

pub use against::against;

#[derive(Deserialize, Default)]
struct Trace {
    total: Total,
    statements: Vec<Said>,
    seen: Vec<Seen>,
    schemas: Vec<String>,
    /// Name, statements sent, rows given.
    tests: Vec<(String, u64, u64)>,
    /// Table → column → how many values at once, how often two rows
    /// shared one, how often it was looked at.
    #[serde(default)]
    columns: Columns,
    /// Table → how many times a test itself added rows to it, and where first.
    #[serde(default)]
    filled: BTreeMap<String, (u64, Frame)>,
}

type Columns = BTreeMap<String, BTreeMap<String, (u64, u64, u64)>>;

/// What every program of a run saw of the columns.
fn learnt(traces: &[Trace]) -> Columns {
    let mut all = Columns::new();
    for (table, columns) in traces.iter().flat_map(|t| &t.columns) {
        for (name, (values, shared, looks)) in columns {
            let one = all.entry(table.clone()).or_default().entry(name.clone()).or_default();
            *one = (one.0.max(*values), one.1 + shared, one.2 + looks);
        }
    }
    all
}

#[derive(Deserialize, Default)]
struct Total {
    units: u64,
    statements: u64,
    unblamed: u64,
    ms: f64,
    faults: u64,
    /// The last of them, in the words of Python.
    #[serde(default)]
    fault: String,
    copied: u64,
    /// Why a table was left as it is in the second run.
    #[serde(default)]
    held: String,
}

#[derive(Deserialize)]
struct Said {
    text: String,
    #[serde(default)]
    plan: Vec<String>,
    /// Kept when a whole table is read.
    schema: Option<usize>,
}

/// One statement sent by one way through the project.
#[derive(Deserialize)]
struct Seen {
    statement: usize,
    /// Outermost first, down to the line that sends it.
    way: Vec<Frame>,
    /// How many times in a unit → in how many units.
    units: BTreeMap<u64, u64>,
    /// How many functions of the way ran once for all its times.
    #[serde(rename = "loop")]
    once: usize,
    values: u64,
    rows: u64,
    share: f64,
    took: f64,
    /// Times with the same values and nothing written in between.
    same: u64,
    ways: Vec<Vec<Frame>>,
    /// In each test: at most in one unit, and in all.
    tests: BTreeMap<usize, (u64, u64)>,
}

#[derive(Deserialize, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Frame(String, u32, String);

/// How many rows each table of this database holds.
pub fn sizes(base: &Path) -> io::Result<std::collections::BTreeMap<String, u64>> {
    Ok(base::Base::open(base)?.all())
}

/// `web`: the source of the project, read only if a statement reads a whole table.
/// `base`: the user's own database, for its rows and its indexes.
/// Without `all`, only how many places there are: on projects never seen, readers
/// would have changed one in four, whatever the kind.
pub fn run(root: &Path, command: &[String], all: bool, base: Option<&Path>, web: &dyn Fn() -> io::Result<Web>) -> io::Result<Value> {
    let base = base.map(base::Base::open).transpose()?;
    let world = World::new(root, command)?;
    let plain = world.run()?;
    let fills = Fills::of(&plain.traces);
    let tables = fills.tables();
    let more = if tables.is_empty() { Ran::default() } else { world.run_with(&tables, &plain, &plain.traces)? };
    let growth = repeats::growth(&plain.traces, &more.traces);
    let mut again = repeats::repeats(&plain.traces, &more.traces, &growth);
    let mut found = if base.is_some() {
        index::indexes(None, base.as_ref(), &plain.traces, &fills, &growth)
    } else if plain.traces.iter().any(|t| !t.schemas.is_empty()) {
        let web = if fills.who == Who::Project { Some(web()?) } else { None };
        index::indexes(web.as_ref(), None, &plain.traces, &fills, &growth)
    } else {
        Default::default()
    };
    if let Some(base) = &base {
        for (times, one) in &mut again {
            let (rows, table) = base.asked(one["seen"].as_array().into_iter().flatten().filter_map(Value::as_str));
            if rows > 0 {
                one["grows"] = format!("your base has {} {} in `{table}`", rows, if rows == 1 { "row" } else { "rows" }).into();
            }
            *times *= rows;
        }
        again.sort_by_key(|f| std::cmp::Reverse(f.0));
    }
    let mut run = plain.told();
    run["more"] = more.told();
    if run["more"]["copied"] == 0 {
        run["more"]["why"] = held(&tables, &more).into();
        // Nothing proves that it grows: how often it is sent is known all the same.
        if let Some((_, one)) = again.iter().filter(|(n, one)| *n >= repeats::LIST && one["kind"] != "again").max_by_key(|f| f.0) {
            run["most"] = json!({"path": one["path"], "line": one["line"], "in": one["in"], "seen": one["seen"][0]});
        }
    }
    found.extend(again.into_iter().map(|f| f.1));
    run["more"]["tables"] = json!(tables);
    run["more"]["reached"] = json!((growth.reached * 100.0).round());
    if all || found.is_empty() {
        return Ok(json!({"found": found, "left": 0, "run": run}));
    }
    let note = format!("{} place{} found, none proven to be felt; --all shows them", found.len(), if found.len() == 1 { "" } else { "s" });
    Ok(json!({"found": [], "left": found.len(), "note": note, "run": run}))
}

/// The tables that the project itself adds rows to, in how many units, and
/// where most often. Not its seeds, nor what a framework writes for it when
/// `manage.py` or a `main` starts it.
fn fed(traces: &[Trace]) -> BTreeMap<String, (u64, &Frame)> {
    let mut fed: BTreeMap<String, (u64, &Frame)> = BTreeMap::new();
    for (t, s) in traces.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
        let Some(into) = t.statements[s.statement].text.strip_prefix("INSERT ").and_then(|x| x.split_once("INTO ")) else { continue };
        let table = into.1.trim_start_matches('"').split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("").to_ascii_lowercase();
        let Some(last) = s.way.last().filter(|_| !s.way.iter().any(|f| seldom(&f.2) || seeds(&f.2)) && s.way.iter().any(|f| !matches!(&*f.2, "<module>" | "main"))) else { continue };
        let units: u64 = s.units.values().sum();
        let one = fed.entry(table).or_insert((0, last));
        *one = (one.0 + units, if units > one.0 { last } else { one.1 });
    }
    fed
}

/// Who adds the rows of a run.
#[derive(PartialEq, Clone, Copy)]
enum Who {
    Project,
    /// The project adds none: the tests put there what it reads.
    Tests,
    /// Nobody was seen adding any: these tables hold some.
    There,
}

struct Fills<'a> {
    rows: BTreeMap<String, Option<(u64, &'a Frame)>>,
    who: Who,
}

impl<'a> Fills<'a> {
    fn of(traces: &'a [Trace]) -> Self {
        let own = fed(traces);
        if !own.is_empty() {
            return Self { rows: own.into_iter().map(|(t, f)| (t, Some(f))).collect(), who: Who::Project };
        }
        let mut rows: BTreeMap<String, Option<(u64, &Frame)>> = BTreeMap::new();
        for (table, (n, at)) in traces.iter().flat_map(|t| &t.filled) {
            rows.entry(table.clone()).or_insert(Some((0, at))).as_mut().expect("just put there").0 += n;
        }
        if !rows.is_empty() {
            return Self { rows, who: Who::Tests };
        }
        Self { rows: learnt(traces).into_keys().map(|t| (t, None)).collect(), who: Who::There }
    }

    /// Those whose rows can be multiplied.
    fn tables(&self) -> Vec<String> {
        if self.who == Who::There { Vec::new() } else { self.rows.keys().cloned().collect() }
    }
}

/// Why nothing was sent again with more rows.
fn held(tables: &[String], more: &Ran) -> String {
    let first = |f: fn(&Total) -> &String| more.traces.iter().map(|t| f(&t.total)).find(|x| !x.is_empty());
    if tables.is_empty() {
        "neither your project nor its tests were seen adding a row".into()
    } else if !more.why.is_empty() {
        more.why.into()
    } else if let Some(why) = first(|t| &t.held) {
        why.clone()
    } else if let Some(fault) = first(|t| &t.fault) {
        format!("the copies failed, {fault}")
    } else if more.traces.is_empty() {
        "the second run sent nothing".into()
    } else {
        "no table could take a copy of its rows".into()
    }
}

fn place(f: &Frame) -> Value {
    json!({"path": f.0, "line": f.1, "in": f.2})
}

/// What the database says of it.
fn whole(plan: &[String]) -> String {
    let read: Vec<&str> = plan.iter().filter(|l| !l.contains("USING")).filter_map(|l| l.strip_prefix("SCAN ")).map(|l| l.trim_start_matches("TABLE ")).filter(|l| !l.starts_with(['(', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']) && *l != "CONSTANT ROW").collect();
    if read.is_empty() { String::new() } else { format!(" [the whole of {} is read each time]", read.join(", ")) }
}

fn short(text: &str) -> String {
    // The columns asked for are seldom what matters.
    let text = match (text.starts_with("SELECT "), text.find(" FROM ")) {
        (true, Some(at)) if at > 60 => format!("SELECT …{}", &text[at..]),
        _ => text.to_owned(),
    };
    sci_uast::cut(&text, 241)
}

fn way(frames: &[Frame]) -> String {
    let mut last = "";
    let mut out = Vec::new();
    for f in frames {
        out.push(format!("{} {}:{}", f.2.rsplit("<locals>.").next().unwrap_or(&f.2), if f.0 == last { "" } else { &f.0 }, f.1));
        last = &f.0;
    }
    if out.len() > 8 {
        out.splice(4..out.len() - 3, ["…".to_owned()]);
    }
    out.join(" → ")
}
