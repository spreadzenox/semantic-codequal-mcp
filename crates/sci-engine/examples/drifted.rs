//! Pairs of functions that do much the same, and the statements each has alone, one JSON per line: what a
//! measure of copies that drifted is drawn from.
//!
//!     drifted <least chance> <repository>...
use sci_dup::Rank;
use sci_engine::copies::Place;
use sci_engine::pair::{compare, Side, Text};
use sci_engine::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Places of a family compared with its first.
const OTHERS: usize = 6;
/// Lines of a function that can be read.
const LONGEST: u32 = 120;

fn lines(s: &Side) -> (u32, u32) {
    let node = s.text.tree.node(s.node);
    let line = |at: u32| s.text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
    (line(node.start), line(node.end))
}

/// The function that holds a place, the smallest one.
fn around<'a>(text: &'a Text, p: &Place) -> Option<(Side<'a>, (u32, u32))> {
    let all = text.tree.functions().map(|n| text.side(n)).map(|s| {
        let at = lines(&s);
        (s, at)
    });
    all.filter(|(_, at)| at.0 <= p.lines.0 + 2 && p.lines.1 <= at.1 + 1).min_by_key(|(_, at)| at.1 - at.0)
}

fn code(text: &Text, (first, last): (u32, u32)) -> String {
    text.source.lines().skip(first as usize - 1).take((last + 1 - first) as usize).collect::<Vec<_>>().join("\n")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let least: f32 = args[0].parse().expect("a chance");
    for repo in &args[1..] {
        let root = Path::new(repo);
        let cache = tempfile::tempdir().expect("a directory");
        let engine = Engine::open(root, Some(cache.path())).expect("a repository");
        let state = engine.refresh(|_, _| {}).expect("read");
        let functions = engine.functions(&state);
        let mut texts: HashMap<String, Option<Text>> = HashMap::new();
        let mut seen: HashSet<Vec<(String, (u32, u32))>> = HashSet::new();
        for f in engine.copies(&state, &functions, true) {
            if f.chance < least || f.rank == Rank::Foreign {
                continue;
            }
            for p in f.places.iter().take(OTHERS) {
                texts.entry(p.path.clone()).or_insert_with(|| Text::open(root, &p.path));
            }
            for other in f.places.iter().take(OTHERS).skip(1) {
                let pair = [&f.places[0], other];
                let [Some(ta), Some(tb)] = pair.map(|p| texts[&p.path].as_ref()) else { continue };
                let (Some((a, at)), Some((b, bt))) = (around(ta, pair[0]), around(tb, pair[1])) else { continue };
                if at.1 - at.0 > LONGEST || bt.1 - bt.0 > LONGEST || ta.path == tb.path && at == bt {
                    continue;
                }
                let mut key = vec![(ta.path.clone(), at), (tb.path.clone(), bt)];
                key.sort();
                if !seen.insert(key) {
                    continue;
                }
                let d = compare(&a, &b, &functions.index).diff;
                if d.only_a.is_empty() && d.only_b.is_empty() && d.changed.is_empty() {
                    continue;
                }
                let swaps: Vec<Value> = d.swaps.iter().map(|s| json!([s.a, s.b])).collect();
                let side = |s: &Side, t: &Text, at, p: &Place| json!({"path": t.path, "name": s.name(), "lines": at, "place": p.lines, "code": code(t, at)});
                println!("{}", json!({"repo": root.file_name().unwrap_or_default().to_string_lossy(), "level": f.level, "chance": f.chance, "count": f.places.len(), "statements": f.statements,
                    "a": side(&a, ta, at, pair[0]), "b": side(&b, tb, bt, pair[1]),
                    "only_a": d.only_a, "only_b": d.only_b, "changed": d.changed, "swaps": swaps}));
            }
        }
    }
}
