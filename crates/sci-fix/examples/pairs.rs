//! What two functions have in common, what is left of each, and what writing the common part once would remove.
//!
//!     pairs <repo> < pairs.jsonl    {"id", "a": {"path", "name", "lines"}, "b": {…}} on each line, one answer for each
use sci_dup::record::What;
use sci_dup::{Level, Rank};
use sci_engine::copies::{Family, Place};
use sci_engine::pair::{compare, Side, Text};
use sci_engine::Engine;
use sci_fix::Project;
use serde_json::{json, Value};
use std::path::Path;

fn side<'a>(text: &'a Text, of: &Value) -> Option<Side<'a>> {
    let line = of["lines"][0].as_u64()? as u32;
    let end = of["lines"][1].as_u64()? as u32;
    let last = of["name"].as_str()?.rsplit(['.', ':']).next()?;
    let line_of = |at: usize| text.source.as_bytes()[..at].iter().filter(|b| **b == b'\n').count() as u32 + 1;
    let all = text.tree.functions().map(|n| (n, text.tree.node(n)));
    let near = all.map(|(n, node)| (text.tree.name(n) != last, line_of(node.start as usize).abs_diff(line) + line_of(node.end as usize).abs_diff(end), n));
    near.min().filter(|(_, far, _)| *far <= 6).map(|(.., n)| text.side(n))
}

fn main() {
    let root = std::env::args().nth(1).expect("a repository");
    let engine = Engine::open(Path::new(&root), None).expect("a project");
    let state = engine.refresh(|_, _| {}).expect("readable");
    let functions = engine.functions(&state);
    let project = Project::new(&engine, &state);
    for line in std::io::stdin().lines() {
        let pair: Value = serde_json::from_str(&line.expect("text")).expect("json");
        let mut out = json!({"id": pair["id"]});
        let open = |s: &Value| Text::open(Path::new(&root), s["path"].as_str().unwrap_or(""));
        let (ta, tb) = (open(&pair["a"]), open(&pair["b"]));
        let sides = (ta.as_ref().and_then(|t| side(t, &pair["a"])), tb.as_ref().and_then(|t| side(t, &pair["b"])));
        let (Some(a), Some(b)) = sides else {
            out["error"] = "not found".into();
            println!("{out}");
            continue;
        };
        let place = |s: &Side| {
            let n = s.text.tree.node(s.node);
            let line = |at: u32| s.text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
            Place { path: s.text.path.clone(), name: s.name().to_owned(), lines: (line(n.start), line(n.end)), unit: 0, steps: (0, 0) }
        };
        let c = compare(&a, &b, &functions.index);
        let sum = |l: &[(u32, u32)]| l.iter().map(|(x, y)| y + 1 - x).sum::<u32>();
        let swaps = |what: Option<What>| c.diff.swaps.iter().filter(|s| s.what == what).map(|s| json!([s.a, s.b, s.times])).collect::<Vec<_>>();
        let (pa, pb) = (place(&a), place(&b));
        out["lines"] = json!([pa.lines.1 + 1 - pa.lines.0, pb.lines.1 + 1 - pb.lines.0]);
        out["diff"] = json!({"names": swaps(Some(What::Name)), "literals": swaps(Some(What::Literal)), "types": swaps(None), "only_a": sum(&c.diff.only_a), "only_b": sum(&c.diff.only_b),
            "changed": [c.diff.changed.iter().map(|x| x.0 .1 + 1 - x.0 .0).sum::<u32>(), c.diff.changed.iter().map(|x| x.1 .1 + 1 - x.1 .0).sum::<u32>()],
            "runs": [c.diff.only_a.len(), c.diff.only_b.len(), c.diff.changed.len()], "signature": c.diff.signature, "rest": c.diff.rest, "same": c.diff.same()});
        out["numbers"] = sci_engine::pair::NAMES.iter().zip(c.features).map(|(n, x)| ((*n).to_owned(), json!(x))).collect::<serde_json::Map<_, _>>().into();
        let fresh = (pa.path.clone(), pa.name.clone());
        let family = Family { level: Level::Gapped, rank: Rank::Code, told: false, also: Vec::new(), part: false, others: Vec::new(), differ: None, places: vec![pa, pb], statements: 0, saved: 0, chance: 1.0, within: None, verdict: None, why: Some(c.diff) };
        let fix = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project.propose_but(&family, Some((&fresh.0, &fresh.1)))));
        match fix {
            Ok(Ok(fix)) => out["fix"] = json!({"removed": fix.removed, "why": fix.why, "left": fix.left}),
            Ok(Err(why)) => out["none"] = why.into(),
            Err(_) => out["none"] = "it failed".into(),
        }
        println!("{out}");
    }
}
