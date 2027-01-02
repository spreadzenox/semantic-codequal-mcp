//! The indexes that the statements of a run lack, each proved by a clock on a
//! filled copy of the real schema.
use super::base::Base;
use super::repeats::Growth;
use super::{place, short, whole, Fills, Frame, Trace, Who};
use sci_slow::whole::link::Web;
use sci_slow::whole::real::{Lack, Real};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

const PROVE: &str = include_str!("prove.py");
/// Times faster with its index, on 20,000 invented rows; and statements timed.
const FASTER: f64 = 10.0;
const TIMED: usize = 300;
/// Rows of the copy, and rows that one unit of use must go through for anybody
/// to wait: about 5 ms. In rows, not in time: the same everywhere. One read of
/// the whole table takes about 1 ms, and of 16 such, readers wanted none mended.
const ROWS: u64 = 20_000;
const FELT: u64 = 100_000;

/// An index that a statement of the run lacks, on a table that grows.
struct Lacked<'a> {
    schema: &'a str,
    statement: &'a str,
    lack: Lack,
    /// Counted in the user's own database, or those of the copy.
    rows: u64,
    at: BTreeMap<&'a Frame, u64>,
    /// Times in one unit with the rows of the tests, then with ten times as many.
    most: (u64, u64),
}

/// Those that make somebody wait, on a table that use fills; then the others,
/// marked `extra`, which readers find too small to matter.
/// `base`: its rows and its indexes, instead of what the source lets guess.
/// A name says little of what a table becomes: the run must have added rows to
/// it. When the project itself adds none, what its tests add, or what was there,
/// is all there is to go by: said, and never more than `extra`.
pub fn indexes(web: Option<&Web>, base: Option<&Base>, traces: &[Trace], fills: &Fills, growth: &Growth) -> Vec<Value> {
    let web = web.filter(|_| fills.who == Who::Project);
    let mut real: BTreeMap<&str, Real> = BTreeMap::new();
    let mut lacked: BTreeMap<(String, Vec<String>, &str), Lacked> = BTreeMap::new();
    for (t, s) in traces.iter().flat_map(|t| t.seen.iter().map(move |s| (t, s))) {
        let said = &t.statements[s.statement];
        let schema = match base {
            Some(b) => &b.schema,
            None => match said.schema.filter(|_| !whole(&said.plan).is_empty()).and_then(|i| t.schemas.get(i)) {
                Some(schema) => schema,
                None => continue,
            },
        };
        let Some(last) = s.way.last() else { continue };
        for lack in real.entry(schema).or_insert_with(|| web.map_or_else(|| Real::known(schema), |w| Real::new(w, schema))).lacks(&said.text.replace(", …", "")) {
            let rows = match base {
                Some(b) => b.rows(&lack.table).unwrap_or(0),
                None if fills.rows.contains_key(&lack.table.to_ascii_lowercase()) => ROWS,
                None => continue,
            };
            let key = (lack.table.clone(), lack.on.clone(), said.text.as_str());
            let one = lacked.entry(key).or_insert_with(|| Lacked { schema, statement: &said.text, lack, rows, at: BTreeMap::new(), most: (0, 0) });
            *one.at.entry(last).or_default() += s.units.iter().map(|(n, of)| n * of).sum::<u64>();
            let way = (said.text.as_str(), &s.way[..]);
            let own = s.units.keys().last().copied().unwrap_or(0);
            let more = growth.most.get(&way).copied().unwrap_or(0).max(own);
            if more > one.most.1 {
                one.most = (own, more);
            }
        }
    }
    let asked: Vec<&Lacked> = lacked.values().take(TIMED).collect();
    let ask: Value = asked.iter().map(|l| json!({"schema": l.schema, "table": l.lack.table, "index": l.lack.index, "statement": l.statement})).collect();
    let timed = prove(&ask).unwrap_or_default();
    // One index serves several statements.
    let mut told: BTreeMap<(&str, &str), Vec<(f64, f64, &Lacked)>> = BTreeMap::new();
    for (l, t) in asked.into_iter().zip(timed) {
        if let Some((before, after, true)) = t.filter(|t| t.0 >= FASTER * t.1) {
            told.entry((&l.lack.table, &l.lack.on[0])).or_default().push((before, after, l));
        }
    }
    let mut out: Vec<(u64, Value)> = told.into_values().map(|mut all| {
        let sent = |l: &Lacked| l.at.values().sum::<u64>();
        let felt = all.iter().any(|x| x.2.most.1 * x.2.rows >= FELT);
        all.sort_by_key(|x| std::cmp::Reverse((x.2.most.1, sent(x.2), x.2.lack.on.len())));
        let first = all[0].2;
        let small = !(felt && first.lack.with_use);
        let mut at: BTreeMap<&Frame, u64> = BTreeMap::new();
        all.iter().flat_map(|x| &x.2.at).for_each(|(f, n)| *at.entry(f).or_default() += n);
        let mut at: Vec<(&Frame, u64)> = at.into_iter().collect();
        at.sort_by_key(|x| (std::cmp::Reverse(x.1), x.0));
        let mut one = place(at[0].0);
        one["kind"] = "index".into();
        if small || (base.is_none() && fills.who != Who::Project) {
            one["extra"] = true.into();
        }
        one["why"] = format!("{}The database reads the whole of `{}`: no index starts with {}", if small { "Small. " } else { "" }, first.lack.table, first.lack.on[0].replace('"', "`")).into();
        let real = base.map_or_else(|| "20,000 invented rows".to_owned(), |_| if first.rows == 1 { "the 1 row of your base".to_owned() } else { format!("the {} rows of your base", first.rows) });
        one["seen"] = all.iter().take(4).map(|(before, after, l)| format!("{}: {:.1} ms lost in each unit on {real} (one read {before:.2} ms, {after:.3} with the index, on 20,000), sent {} in the run: {}", often(l.most), (before - after) * l.most.1 as f64 * l.rows as f64 / ROWS as f64, if sent(l) == 1 { "once".to_owned() } else { format!("{} times", sent(l)) }, short(l.statement))).collect();
        if let Some(Some((units, by))) = fills.rows.get(&first.lack.table.to_ascii_lowercase()) {
            let who = if fills.who == Who::Project { format!("{} {} of the run added rows to `{}`, most often", units, if *units == 1 { "unit" } else { "units" }, first.lack.table) } else { format!("only your tests add rows to `{}` in this run,", first.lack.table) };
            one["grows"] = format!("{who} at {}:{}", by.0, by.1).into();
        }
        one["do"] = format!("{};", first.lack.index).into();
        one["also"] = at[1..].iter().take(6).map(|x| place(x.0)).collect();
        (all.iter().map(|x| x.2.most.1 * x.2.rows).max().unwrap_or(0), one)
    }).collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1["do"].as_str().cmp(&b.1["do"].as_str())));
    out.into_iter().map(|x| x.1).collect()
}

fn often((own, more): (u64, u64)) -> String {
    let times = |n: u64| if n == 1 { "once".into() } else { format!("{n} times") };
    if more > own { format!("{} in one unit, {} with ten times the rows", times(own), times(more)) } else { format!("{} in one unit", times(own)) }
}

/// Milliseconds before and after, and whether the index is used.
type Timed = Option<(f64, f64, bool)>;

fn prove(ask: &Value) -> Option<Vec<Timed>> {
    let mut child = Command::new("python3").args(["-I", "-c", PROVE]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    // Dropped once written, so that the other side sees the end.
    child.stdin.take()?.write_all(ask.to_string().as_bytes()).ok()?;
    serde_json::from_slice(&child.wait_with_output().ok()?.stdout).ok()
}
