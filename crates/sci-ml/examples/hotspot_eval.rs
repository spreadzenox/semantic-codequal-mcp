//! Batch runner of the graph hotspot head, for parity and audit measurements.
//!
//! `hotspot_eval <hotspot.bin>` reads one JSON object per stdin line,
//! `{"nodes": [[opcode, start, end], ...], "edges": [[from, to, dependence], ...],
//! "context": [16 floats]}` (the packed `graphs.jsonl.gz` rows of the campaign), and
//! writes `{"scores": [...], "logits": [...], "top": [start, end] | null}` per line.
//! `top` is the span of the best node with a non-empty span. A `null` line in gives
//! `null` out.

use sci_ml::hotspot::{HotspotGraph, HotspotModel, CONTEXT};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: hotspot_eval <hotspot.bin>")?;
    let model = HotspotModel::parse(&std::fs::read(path)?)?;
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in stdin.lock().lines() {
        let row: Value = serde_json::from_str(&line?)?;
        if row.is_null() {
            writeln!(out, "null")?;
            continue;
        }
        let nodes = row["nodes"].as_array().ok_or("nodes")?;
        let opcodes: Vec<&str> = nodes.iter().map(|n| n[0].as_str().unwrap_or("")).collect();
        let edges: Vec<(usize, usize, &str)> = row["edges"]
            .as_array()
            .ok_or("edges")?
            .iter()
            .map(|e| {
                (
                    e[0].as_u64().unwrap_or(u64::MAX) as usize,
                    e[1].as_u64().unwrap_or(u64::MAX) as usize,
                    e[2].as_str().unwrap_or(""),
                )
            })
            .collect();
        let mut context = [0f32; CONTEXT];
        if let Some(values) = row["context"].as_array() {
            for (slot, value) in context.iter_mut().zip(values) {
                *slot = value.as_f64().unwrap_or(0.) as f32;
            }
        }
        let Some(result) = model.run(&HotspotGraph::new(&opcodes, &edges), &context) else {
            writeln!(out, "null")?;
            continue;
        };
        let top = result.ranking().into_iter().find_map(|k| {
            let (start, end) = (nodes[k][1].as_u64()?, nodes[k][2].as_u64()?);
            (start < end).then_some([start, end])
        });
        writeln!(
            out,
            "{}",
            json!({"scores": result.node_scores, "logits": result.logits.as_slice(), "top": top})
        )?;
    }
    Ok(())
}
