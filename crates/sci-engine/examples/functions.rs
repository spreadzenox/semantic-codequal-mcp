//! The functions of each text: `{"key", "path", "code"}` a line in, `{"key", "functions": [[name, first, last], …]}` out.
use sci_engine::parallel;
use serde_json::{json, Value};

fn main() {
    let mut lines = std::io::stdin().lines();
    loop {
        // A part at a time: the history of a repository does not fit in memory.
        let some: Vec<String> = lines.by_ref().take(2000).map(|l| l.expect("text")).collect();
        if some.is_empty() {
            return;
        }
        let out = parallel(&some, |line| {
            let q: Value = serde_json::from_str(line).ok()?;
            let record = std::panic::catch_unwind(|| sci_engine::record::compute(q["path"].as_str()?, q["code"].as_str()?, "")).ok()??;
            let all: Vec<Value> = record.functions.iter().map(|f| json!([f.name, f.start_line, f.end_line])).collect();
            Some(json!({"key": q["key"], "functions": all}))
        });
        out.into_iter().flatten().for_each(|x| println!("{x}"));
    }
}
