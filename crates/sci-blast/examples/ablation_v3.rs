//! JSONL input: id, component, left_source and right_source, or a single
//! source for legacy fixtures. A prediction is null or two
//! half-open byte ranges, relative to their respective input sources.
//! Timing covers the search on a common pre-lowered snapshot.
use sci_blast::{bio_search, BioConfig, BioSearchOptions, FunctionStream, DEFAULT_CELL_BUDGET};
use sci_blast::{ordered_instructions, Location, Profile, Significance};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

// Process-wide high water mark, including the shared lowered snapshot.
fn peak_bytes() -> io::Result<u64> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let kib = status
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| io::Error::other("missing process high water mark"))?;
    Ok(kib * 1024)
}

const VARIANTS: [&str; 6] = [
    "baseline",
    "two_hit",
    "nul_inverse",
    "weighted_seeds",
    "maximal_repeats",
    "combined",
];

fn options(variant: &str, cell_budget: usize) -> BioSearchOptions {
    let on = |s| variant == "combined" || variant == s;
    BioSearchOptions {
        use_two_hit: on("two_hit"),
        use_nul_inverse: on("nul_inverse"),
        use_weighted_seeds: on("weighted_seeds"),
        use_maximal_repeats: on("maximal_repeats"),
        cell_budget,
        ..Default::default()
    }
}

fn source<'a>(case: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields
        .iter()
        .find_map(|k| case[k].as_str().or_else(|| case[k]["source"].as_str()))
}

fn lower(src: &str) -> Result<sci_ir::ModuleIr, String> {
    let parsed = sci_frontend_py::PythonFrontend::new().parse("case.py", src);
    if parsed.tree().root_node().has_error() {
        return Err("invalid Python source".into());
    }
    let module = parsed.lower();
    module
        .validate()
        .map_err(|e| format!("invalid IR: {e:?}"))?;
    Ok(module)
}

fn profile(modules: &[sci_ir::ModuleIr], location: &Location) -> Profile {
    let module = &modules[location.span.file as usize];
    let ir = module
        .functions
        .iter()
        .find(|f| f.id == location.function)
        .unwrap();
    Profile::of_instructions(
        ir,
        ordered_instructions(ir)[location.ordinals.clone()]
            .iter()
            .copied(),
    )
}

fn streams(module: &sci_ir::ModuleIr, file: u32) -> Vec<FunctionStream> {
    module
        .functions
        .iter()
        .filter(|f| f.id != 0 || module.functions.len() == 1)
        .map(|ir| {
            let mut s = FunctionStream::from(ir);
            for op in &mut s.operations {
                op.span.file = file;
            }
            s
        })
        .collect()
}

fn evaluate(
    case: &Value,
    index: usize,
    budget: usize,
    out: &mut impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    let pair_id = ["pair_id", "id", "name", "case_id"]
        .into_iter()
        .find_map(|key| case.get(key))
        .cloned()
        .unwrap_or(json!(index.to_string()));
    let component = case
        .get("component_id")
        .or_else(|| case.get("component"))
        .unwrap_or(&pair_id);
    let modules;
    let separate = if let Some(src) = source(case, &["source", "code"]) {
        modules = vec![lower(src)?];
        false
    } else {
        let a = source(case, &["left_source", "left", "source_a", "a"])
            .ok_or("missing source or left_source")?;
        let b = source(case, &["right_source", "right", "source_b", "b"])
            .ok_or("missing right_source")?;
        modules = vec![lower(a)?, lower(b)?];
        true
    };
    let snapshot: Vec<_> = modules
        .iter()
        .enumerate()
        .flat_map(|(i, m)| streams(m, i as u32))
        .collect();
    let refs: Vec<_> = snapshot.iter().collect();
    let config = BioConfig::default();
    for offset in 0..VARIANTS.len() {
        let variant = VARIANTS[(index + offset) % VARIANTS.len()];
        let opt = options(variant, budget);
        let start = Instant::now();
        let r = bio_search(&refs, &config, &opt);
        let best = r.matches.iter().find(|m| {
            let (a, b) = (&m.left, &m.right);
            m.corrected_score_q16.is_some_and(|s| s > 0)
                && a.ordinals.len().min(b.ordinals.len()) >= sci_blast::MIN_SIGNIFICANT_OPERATIONS
                && if separate {
                    a.span.file != b.span.file
                } else {
                    a.span.end <= b.span.start
                }
                && Significance::between(&profile(&modules, a), &profile(&modules, b)).reportable()
        });
        let elapsed = start.elapsed();
        let prediction = best.map(|m| [&m.left, &m.right].map(|l| [l.span.start, l.span.end]));
        let row = json!({
            "id":pair_id, "component":component, "split":case["split"],
            "profile":variant,"match":best.is_some(),
            "left":prediction.map(|p|p[0]),"right":prediction.map(|p|p[1]),
            "latency_ms":elapsed.as_secs_f64()*1000.0,"memory_bytes":peak_bytes()?,
            "saturated":r.stats.saturated_keys>0,"timeout":false,
            "raw_score":best.map(|m|m.raw_score),"corrected_score_q16":best.and_then(|m|m.corrected_score_q16),
            "elapsed_us":elapsed.as_micros(),"cells":r.stats.cells,"cell_budget":budget,
            "truncated":r.stats.truncated||r.stats.hits_truncated,"saturated_keys":r.stats.saturated_keys,
            "hits_truncated":r.stats.hits_truncated,"extensions_truncated":r.stats.extensions_truncated
        });
        serde_json::to_writer(&mut *out, &row)?;
        writeln!(out)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut reader: Box<dyn BufRead> = Box::new(io::stdin().lock());
    let mut input = None;
    let mut budget = DEFAULT_CELL_BUDGET;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--input" => {
                input = Some(args.next().ok_or("missing input path")?);
            }
            "--cell-budget" => budget = args.next().ok_or("missing budget")?.parse()?,
            _ => return Err(format!("unrecognized argument {flag}").into()),
        }
    }
    let mut gzip = None;
    if let Some(path) = input {
        if path.ends_with(".gz") {
            let mut child = Command::new("gzip")
                .args(["-dc", "--", &path])
                .stdout(Stdio::piped())
                .spawn()?;
            reader = Box::new(BufReader::new(
                child.stdout.take().ok_or("missing gzip output")?,
            ));
            gzip = Some(child);
        } else {
            reader = Box::new(BufReader::new(std::fs::File::open(path)?));
        }
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    for (i, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let case: Value =
            serde_json::from_str(&line).map_err(|e| format!("line {}: {e}", i + 1))?;
        evaluate(&case, i, budget, &mut out).map_err(|e| format!("line {}: {e}", i + 1))?;
    }
    if let Some(mut child) = gzip {
        if !child.wait()?.success() {
            return Err("gzip input failed".into());
        }
    }
    out.flush()?;
    Ok(())
}
