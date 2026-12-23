//! Compact instruction graphs from the same IR as sci inspect-semantic-ir.
//! Input lines are [source, function id]. Offsets are relative to source.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::BufRead;

fn graph(source: &str, id: u32) -> Option<Value> {
    let module = sci_frontend_py::lower_python("input.py", source);
    module.validate().ok()?;
    let f = module.functions.iter().find(|f| f.id == id)?;
    let mut ids = BTreeMap::new();
    let mut nodes = Vec::new();
    for inst in f
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|i| f.span.intersects(&i.span))
    {
        ids.insert(inst.id, nodes.len());
        nodes.push(json!([inst.opcode, inst.span.start, inst.span.end]));
    }
    let edges: Vec<_> = f
        .pdg
        .iter()
        .filter_map(|e| {
            let a = ids.get(&e.from)?;
            let b = ids.get(&e.to)?;
            Some(json!([a, b, e.kind]))
        })
        .collect();
    Some(json!({"nodes":nodes,"edges":edges}))
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    for line in std::io::stdin().lock().lines() {
        let (source, id): (String, u32) = serde_json::from_str(&line?)?;
        println!("{}", serde_json::to_string(&graph(&source, id))?);
    }
    Ok(())
}
