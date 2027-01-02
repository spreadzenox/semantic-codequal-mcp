//! What the project says several times without repeating a statement: its
//! constants, settings, queries and conditions.
use crate::App;
use sci_engine::files::below;
use sci_engine::copies::Family;
use sci_engine::State;
use sci_rules::{Finding, What};
use serde_json::{json, Value};

/// How many readings found such an answer worth writing once, of how many: 250 answers of 98
/// repositories nobody had tuned on, each read by two readers. A measure of each kind and nothing
/// more: it says nothing of one answer against another. Of the other kinds too few were read.
const READ: [(What, u32, u32); 4] = [(What::Pattern, 49, 70), (What::Address, 47, 76), (What::Table, 64, 110), (What::Constant, 104, 212)];

/// The share readers found useful among the answers of this kind, when enough were read.
pub fn read(what: What) -> Option<f32> {
    READ.iter().find(|r| r.0 == what).map(|r| r.1 as f32 / r.2 as f32)
}

/// Places, things shared and differences named for one, and the length of a text:
/// who asks reads all of it, the count tells the rest.
const PLACES: usize = 5;
const SHARES: usize = 5;
const DRIFTS: usize = 4;
const LONG: usize = 80;

pub struct Data {
    pub told: Vec<Finding>,
    /// Those not asked for.
    pub left_out: usize,
    /// All of them, before those told in a copy and those held back are cut.
    pub total: usize,
}

/// In the order of what one correction changes. Told only to who asks, for all of it or for a least
/// share of useful ones: too few are worth it to say them to everybody.
/// `families`: the copies of code told beside it, whose content is not told twice.
pub fn data(app: &App, state: &State, families: &[Family], under: &str, least: Option<f32>, all: bool) -> Data {
    let list = app.engine().facts(state);
    let told = |f: &Finding| {
        let inside = |p: &sci_rules::Place, of: &sci_engine::copies::Place| p.path == of.path && of.lines.0 <= p.lines.0 && p.lines.1 <= of.lines.1;
        families.iter().any(|c| f.places.iter().all(|p| c.places.iter().any(|of| inside(p, of))))
    };
    let mut found = sci_rules::find(&list);
    found.retain(|f| f.places.iter().any(|p| below(&p.path, under)));
    // One total for every way of asking, before the cuts below.
    let total = found.len();
    found.retain(|f| !(f.what != What::Table && told(f)));
    found.retain(|f| least.map_or(all, |least| read(f.what).unwrap_or(0.0) >= least));
    Data { left_out: total - found.len(), total, told: found }
}

/// "table", or "3 tables" when one answer tells of three.
pub fn what(word: &str, joined: u64) -> String {
    match word {
        "table" | "constant" if joined > 1 => format!("{joined} {word}s"),
        _ => word.to_owned(),
    }
}

/// What differs, as `duplicates` says it: each difference with `differs:` before it.
pub fn differs(drift: &[String]) -> Vec<String> {
    drift.iter().take(DRIFTS).map(|d| format!("differs: {d}")).collect()
}

pub fn said(f: &Finding) -> Value {
    // Each file once before a second place of the same file.
    let mut seen = std::collections::HashSet::new();
    let (first, more): (Vec<_>, Vec<_>) = f.places.iter().partition(|p| seen.insert(p.path.as_str()));
    let places: Vec<Value> = first.into_iter().chain(more).take(PLACES).map(|p| json!({"path": p.path, "name": p.name, "lines": [p.lines.0, p.lines.1]})).collect();
    let cut = |s: &String| sci_uast::cut(s, LONG);
    let mut out = json!({
        "kind": "data",
        "what": f.what.word(),
        "count": f.places.len(),
        "joined": f.joined,
        "places": places,
        "shares": f.shares.iter().take(SHARES).map(cut).collect::<Vec<_>>(),
        "shared": f.shared,
    });
    if let Some((_, useful, of)) = READ.iter().find(|r| r.0 == f.what) {
        out["read"] = json!({"useful": useful, "of": of});
    }
    if let Some(home) = &f.home {
        out["home"] = json!(home);
    }
    if !f.drift.is_empty() {
        out["drift"] = json!(f.drift.iter().take(DRIFTS).collect::<Vec<_>>());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_few_have_read_has_no_figure() {
        assert_eq!(read(What::Pattern), Some(0.7));
        assert_eq!((read(What::Query), read(What::Resource), read(What::Rule), read(What::File)), (None, None, None, None));
    }
}
