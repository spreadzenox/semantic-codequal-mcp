//! JSONL adapter for Python jobs. Each line contains a source blob, two
//! function ids and optionally two half-open UTF-8 byte ranges. Each answer
//! carries the F2/2 rows and `site_spans` (site_id, byte and line range,
//! call_path_key) aligned with `site`, in the coordinates of `source`, and
//! the static runtime `opaque_dominant` rule of the first function with its
//! sci-cost part (`sci_cost_opaque`).
use sci_core::ml::features::{extract_features, Fragment};
use std::io::BufRead;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: String,
    functions: [u32; 2],
    spans: Option<[[u64; 2]; 2]>,
}

fn extract(line: &str) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let request: Request = serde_json::from_str(line)?;
    let source = request.source.as_str();
    let module = sci_frontend_py::lower_python("input.py", source);
    module.validate().map_err(|_| "invalid IR")?;
    let function = |id| {
        module
            .functions
            .iter()
            .find(|f| f.id == id)
            .ok_or("unknown function")
    };
    let [a, b] = request.functions.map(function);
    let (a, b) = (a?, b?);
    let [left, right] = request.spans.map_or_else(
        || [a.span.clone(), b.span.clone()],
        |spans| {
            spans.map(|[start, end]| sci_ir::Span {
                file: 0,
                start,
                end,
            })
        },
    );
    for (f, s) in [(a, &left), (b, &right)] {
        if s.start >= s.end
            || !f.span.contains(s)
            || source.get(s.start as usize..s.end as usize).is_none()
        {
            return Err("invalid fragment range".into());
        }
    }
    let comparison = sci_blast::compare_chunks(a, &left, b, &right)?;
    let report = sci_cost::ModuleCostAnalyzer::with_source_text(&module, source).analyze();
    // Runtime abstention rule of the first function (the perf target), so jobs
    // measure opacity as served instead of reading ground-truth masks.
    let sci_cost_opaque = sci_core::ml::sci_cost_opaque(a, &report);
    let opaque_dominant = sci_core::ml::static_opaque_dominant(a, &report);
    let mut row = extract_features(
        Fragment {
            ir: a,
            source,
            span: &left,
            projections: &[],
        },
        Fragment {
            ir: b,
            source,
            span: &right,
            projections: &[],
        },
        &comparison,
        &report,
    );
    if let Some(object) = row.as_object_mut() {
        object.insert("sci_cost_opaque".into(), sci_cost_opaque.into());
        object.insert("opaque_dominant".into(), opaque_dominant.into());
    }
    Ok(row)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for line in std::io::stdin().lock().lines() {
        println!("{}", extract(&line?)?);
    }
    Ok(())
}
