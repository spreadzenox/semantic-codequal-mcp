//! What each function written since a commit is close to, in the order they are looked at, and what decides whether it is told.
//!
//!     why <repo> <commit> [how many]    one line of JSON for each function written
use sci_engine::reuse::Candidate;
use sci_engine::Engine;
use serde_json::{json, Value};
use std::path::Path;

fn one(c: &Candidate) -> Value {
    json!({
        "path": c.path, "name": c.name, "lines": [c.lines.0, c.lines.1], "told": c.told, "chance": c.chance, "again": c.again, "close": c.close, "saves": c.saves(),
        "same": c.same_code(), "exact": c.exact(), "calls": c.calls, "twin": c.twin.is_some(), "statements": c.compared.as_ref().map(|d| d.statements()),
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (root, base) = (args.next().expect("a repository"), args.next().expect("a commit"));
    let most = args.next().and_then(|n| n.parse().ok()).unwrap_or(12);
    let engine = Engine::open(Path::new(&root), None).expect("a project");
    let state = engine.refresh(|_, _| {}).expect("readable");
    let functions = engine.functions(&state);
    let checked = engine.check(&state, &functions, &base, most).expect("a change");
    for w in &checked.written {
        let near: Vec<Value> = w.candidates.iter().map(one).collect();
        println!("{}", json!({"path": w.path, "name": w.name, "lines": [w.lines.0, w.lines.1], "new": w.new, "near": near}));
    }
}
