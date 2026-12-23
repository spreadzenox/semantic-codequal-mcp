//! Blind streaming driver. Only the envelope sees the opaque correlation ID.
use sci_norm::LawSet;
use sci_verify::{evaluate_function_coverage, verify_python, Options, VerifyOutcome};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Record {
    Coverage {
        id: Value,
        source: String,
    },
    Pair {
        id: Value,
        left: String,
        right: String,
    },
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let laws = LawSet::python_loop_v3_core();
    let opts = Options::default().force_fallback(true);
    let mut blockers = BTreeMap::new();
    let mut world_blockers = BTreeMap::new();
    // Telemetry over combined-certified functions: count, with a loop
    // summary, with a replayed lift, steps, max paths, implicit raises.
    let mut shapes = [0usize; 6];
    for line in io::stdin().lock().lines() {
        let (id, mut prediction) = match serde_json::from_str(&line?)? {
            Record::Coverage { id, source } => {
                let module = sci_frontend_py::lower_python("coverage.py", &source);
                let report = evaluate_function_coverage((&module, 1, &source), &laws);
                if let Some(reason) = report.blocker {
                    *blockers.entry(reason).or_insert(0) += 1;
                }
                if let Some(reason) = report.world_blocker {
                    *world_blockers.entry(reason).or_insert(0) += 1;
                }
                if let (None, Some(s)) = (report.blocker, report.shape) {
                    shapes[0] += 1;
                    shapes[1] += usize::from(s.loops > 0);
                    shapes[2] += usize::from(s.lifted > 0);
                    shapes[3] += s.steps;
                    shapes[4] = shapes[4].max(s.paths);
                    shapes[5] += s.implicit_raises;
                }
                (id, serde_json::to_value(report)?)
            }
            Record::Pair { id, left, right } => {
                let verdict = match verify_python(&left, &right, &laws, &opts) {
                    VerifyOutcome::Equal {
                        conditional: false,
                        assumptions,
                        ..
                    } if assumptions.is_empty() => "Equal",
                    VerifyOutcome::Different { .. } => "Different",
                    _ => "Unknown",
                };
                (id, json!({"verdict":verdict}))
            }
        };
        prediction["id"] = id;
        serde_json::to_writer(&mut out, &prediction)?;
        writeln!(out)?;
    }
    out.flush()?;
    eprintln!("combined blockers {}", serde_json::to_string(&blockers)?);
    eprintln!(
        "+world blockers {}",
        serde_json::to_string(&world_blockers)?
    );
    eprintln!(
        "combined outcome models {} with-loop-summary {} with-lift {} steps {} max-paths {} implicit-raises {}",
        shapes[0], shapes[1], shapes[2], shapes[3], shapes[4], shapes[5]
    );
    Ok(())
}
