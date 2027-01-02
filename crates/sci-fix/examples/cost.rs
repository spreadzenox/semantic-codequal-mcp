//! What it would take to write once what some places repeat.
//!
//!     cost <repo> < places     a line for each: a name, then `path:line` of its first places
use sci_engine::Engine;
use sci_fix::Project;
use serde_json::{json, Value};
use std::path::Path;

fn main() {
    let repo = std::env::args().nth(1).expect("a folder");
    let engine = Engine::open(Path::new(&repo), None).expect("a project");
    let state = engine.refresh(|_, _| {}).expect("readable");
    let functions = engine.functions(&state);
    let families = engine.copies(&state, &functions, false);
    let project = Project::new(&engine, &state);
    for line in std::io::stdin().lines() {
        let line = line.expect("text");
        let mut words = line.split('\t');
        let (name, places) = (words.next().unwrap_or(""), words.map(|w| w.rsplit_once(':').map(|(p, l)| (p, l.parse::<u32>().unwrap_or(0))).expect("path:line")).collect::<Vec<_>>());
        let held = |f: &&sci_engine::copies::Family| places.iter().all(|(p, l)| f.places.iter().any(|q| q.path == *p && q.lines.0 == *l));
        // The one with the fewest places has nothing more than what is asked.
        let Some(of) = families.iter().filter(held).min_by_key(|f| f.places.len()) else {
            println!("{}", json!({"id": name, "found": false}));
            continue;
        };
        let copy = || {
            let mut one = sci_engine::copies::Family { places: of.places.iter().map(|p| sci_engine::copies::Place { path: p.path.clone(), name: p.name.clone(), ..*p }).collect(), also: Vec::new(), verdict: None, why: None, others: Vec::new(), ..*of };
            let first = |p: &sci_engine::copies::Place| places.iter().position(|(q, l)| p.path == *q && p.lines.0 == *l).unwrap_or(usize::MAX);
            one.places.sort_by_key(first);
            one
        };
        let mut proved = vec![copy()];
        engine.prove(&mut proved);
        let (family, all, mut two) = (&proved[0], copy(), copy());
        two.places.truncate(2);
        let written = |f| match project.propose(f) {
            Ok(x) => json!({"removed": x.removed, "why": x.why, "left": x.left, "doubt": x.doubt, "sure": x.sure, "added": x.added, "open": x.open, "edits": x.edits.len()}),
            Err(why) => why.into(),
        };
        let verdict = |v: &Option<sci_run::Verdict>| match v {
            Some(sci_run::Verdict::Mergeable { parameters, shared, places, worlds, .. }) => json!({"kind": "with", "parameters": parameters.iter().map(|p| json!([p.option, p.attribute, p.left, p.right])).collect::<Vec<_>>(), "shared": shared, "places": places, "worlds": worlds}),
            Some(v) => format!("{v:?}").chars().take(300).collect::<String>().into(),
            None => Value::Null,
        };
        let mut pairs = vec![json!({"why": family.why, "verdict": verdict(&family.verdict)})];
        pairs.extend(family.others.iter().map(|(why, v)| json!({"why": why, "verdict": verdict(v)})));
        println!("{}", json!({
            "id": name, "found": true, "level": format!("{:?}", of.level), "rank": format!("{:?}", of.rank), "chance": of.chance, "statements": of.statements,
            "places": family.places.iter().map(|p| json!([p.path, p.lines.0, p.lines.1, p.name])).collect::<Vec<_>>(),
            "pairs": pairs, "all": written(&all), "two": written(&two),
        }));
    }
}
