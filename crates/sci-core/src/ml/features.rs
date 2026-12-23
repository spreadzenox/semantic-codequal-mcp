//! F2/2 raw features. Unknown observations are null on the wire and masked
//! before inference. Normalization belongs exclusively to the bundle.
use super::semantic::{family, SemanticIr};
use super::*;
use sci_blast::{ChunkComparison, Step};
use sci_ir::Span;
use std::collections::BTreeSet;

/// Canonical size at which symbolic costs become site magnitudes:
/// O(1) ~ 1, O(log n) ~ 4.6, O(n) ~ 100, O(n log n) ~ 460, O(n^2) ~ 1e4,
/// O(n^3) ~ 1e6, O(2^n) ~ 1e9 (recursion trees, exponent capped at 30).
pub const CANONICAL_N: f64 = 100.0;

pub struct Fragment<'a> {
    pub ir: &'a FunctionIr,
    pub source: &'a str,
    pub span: &'a Span,
    pub projections: &'a [[f32; 128]],
}

pub struct LocalFeatures {
    pub pair: PairFeatureVector,
    pub span: [f32; 16],
    pub valid: [f32; 16],
    pub reversed: bool,
}

fn mean(rows: &[[f32; 128]]) -> Option<[f32; 128]> {
    let mut m = [0.; 128];
    for (i, x) in m.iter_mut().enumerate() {
        *x = (rows.iter().map(|r| r[i] as f64).sum::<f64>() / rows.len() as f64) as f32;
    }
    let norm = m.iter().map(|x| x * x).sum::<f32>().sqrt();
    (norm.is_finite() && norm > 1e-12).then(|| m.map(|x| x / norm))
}

fn syntax(source: &str, span: &Span) -> Option<(usize, usize)> {
    let parsed = sci_frontend_py::PythonFrontend::new().parse("input.py", source);
    let mut stack = vec![parsed.tree().root_node()];
    let (mut bytes, mut count) = (0, 0);
    while let Some(node) = stack.pop() {
        let (lo, hi) = (node.start_byte() as u64, node.end_byte() as u64);
        if hi <= span.start || lo >= span.end || node.kind() == "comment" {
            continue;
        }
        if node.is_error() || node.is_missing() {
            return None;
        }
        if lo >= span.start
            && hi <= span.end
            && node.is_named()
            && node.kind() != "pass_statement"
            && node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "block" | "module"))
            && !(node.kind() == "expression_statement"
                && node.named_child(0).is_some_and(|n| n.kind() == "string"))
        {
            count += 1;
        }
        if node.child_count() == 0 {
            bytes += (hi.min(span.end) - lo.max(span.start)) as usize;
        } else {
            let mut cursor = node.walk();
            stack.extend(node.children(&mut cursor));
        }
    }
    Some((bytes, count))
}

pub fn local_features<'a>(
    mut a: Fragment<'a>,
    mut b: Fragment<'a>,
    cmp: &ChunkComparison,
) -> LocalFeatures {
    let key = |s: &Fragment<'_>| {
        (
            sci_ml::config::sha256_hex(s.source.as_bytes()),
            s.span.start,
            s.span.end,
        )
    };
    let reversed = key(&b) < key(&a);
    if reversed {
        std::mem::swap(&mut a, &mut b)
    }
    let mut pair = build_pair_features(a.ir, b.ir, cmp);
    let sem = [
        SemanticIr::new(a.ir, Some(a.source)).scoped(a.span),
        SemanticIr::new(b.ir, Some(b.source)).scoped(b.span),
    ];
    semantic_ir_features(&sem[0], &sem[1], &mut pair.x, &mut pair.valid);
    let mut span = [0.; 16];
    let mut valid = [0.; 16];
    let mut put = |i: usize, x: f32| {
        span[i] = x;
        valid[i] = 1.;
    };
    if let Some(stats) = sci_ml::maxsim::maxsim_v2(a.projections, b.projections, None, None) {
        pair.x[256..264].copy_from_slice(&stats);
        pair.valid[256..264].fill(1.);
        pair.modalities[1] = 1.;
        if let Some((x, y)) = mean(a.projections).zip(mean(b.projections)) {
            for i in 0..128 {
                pair.x[i] = (x[i] - y[i]).abs();
                pair.x[128 + i] = x[i] * y[i];
            }
            pair.valid[..256].fill(1.);
            pair.modalities[0] = 1.;
        }
    }
    let ops = [
        sci_blast::ordered_instructions(a.ir),
        sci_blast::ordered_instructions(b.ir),
    ];
    let mut lengths = [0; 2];
    let mut symbols = Vec::new();
    pair.valid[304..].fill(0.);
    pair.x[304..].fill(0.);
    let (mut unknown, mut applicable) = (0_u64, 0_u64);
    let mut frequency: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, s) in [&a, &b].iter().enumerate() {
        let insts: Vec<_> = ops[i]
            .iter()
            .copied()
            .filter(|x| s.span.contains(&x.span) && x.span.end > x.span.start)
            .collect();
        lengths[i] = insts.len();
        if let Some((bytes, count)) = syntax(s.source, s.span) {
            put(i, bytes as f32);
            put(2 + i, count as f32);
        }
        let profile = sci_blast::Profile::of_instructions(s.ir, insts.iter().copied());
        symbols.push(profile.symbols.into_iter().collect::<BTreeSet<_>>());
        put(12 + i, f32::from(profile.boilerplate));
        if !insts.is_empty() {
            let mut hist = BTreeMap::new();
            let defs: BTreeSet<_> = insts
                .iter()
                .flat_map(|x| x.results.iter().copied())
                .collect();
            let mut edges = 0;
            for x in &insts {
                *hist.entry(&x.opcode).or_insert(0usize) += 1;
                edges += x.args.iter().filter(|id| defs.contains(*id)).count();
            }
            let n = insts.len() as f32;
            put(
                6 + i,
                hist.values()
                    .map(|&v| {
                        let p = v as f32 / n;
                        -p * p.log2()
                    })
                    .sum(),
            );
            put(10 + i, 2. * edges as f32 / n);
            // Expression roots: salient instructions whose value is not
            // consumed inside the fragment (statements, sinks, exits).
            let used: BTreeSet<_> = insts.iter().flat_map(|x| x.args.iter()).collect();
            let roots = insts
                .iter()
                .filter(|x| {
                    !sem[i].is_plumbing(x.id) && x.results.first().is_none_or(|v| !used.contains(v))
                })
                .count();
            put(4 + i, roots as f32);
            for x in &insts {
                *frequency.entry(sem[i].token(x.id)).or_default() += 1;
            }
        }
        let m = ResolutionMetrics::for_function(s.ir);
        for (j, f) in [&m.dispatch, &m.types, &m.effects].iter().enumerate() {
            let k = 304 + i * 12 + 4 * j;
            let missing = f.applicable.saturating_sub(f.evaluated);
            unknown += missing + f.unknown;
            applicable += f.applicable;
            if f.applicable > 0 {
                pair.x[k..k + 4].copy_from_slice(
                    &[f.exact, f.approx + f.conditional, f.unknown, missing]
                        .map(|x| x as f32 / f.applicable as f32),
                );
                pair.valid[k..k + 4].fill(1.);
            }
        }
    }
    pair.critical_unknown_fraction = if applicable == 0 {
        1.
    } else {
        unknown as f32 / applicable as f32
    };
    let union = symbols[0].union(&symbols[1]).count();
    if union > 0 {
        put(
            8,
            symbols[0].intersection(&symbols[1]).count() as f32 / union as f32,
        );
    }
    if let Some(f) = &cmp.factorization {
        if let Some(x) = f.compat_in {
            put(14, f32::from(x == 1.));
        }
        if let Some(x) = f.compat_out {
            put(15, f32::from(x == 1.));
        }
    }
    for k in (280..304).step_by(3) {
        pair.valid[k] = pair.valid[k + 1].max(pair.valid[k + 2]);
    }
    for (m, k) in [(3, 280), (4, 286), (5, 289), (6, 292), (7, 298)] {
        pair.modalities[m] = pair.valid[k];
    }
    pair.x[264..277].fill(0.);
    pair.valid[264..277].fill(0.);
    if reversed {
        pair.x.swap(277, 278);
    }
    pair.modalities[2] = f32::from(cmp.alignment.is_some());
    if let Some(al) = &cmp.alignment {
        let (l, r) = (usize::from(reversed), usize::from(!reversed));
        let total = frequency.values().sum::<usize>().max(1) as f32;
        let idf = |token: &str| {
            let count = frequency.get(token).copied().unwrap_or(0).max(1) as f32;
            (1. + total / count).ln()
        };
        let (mut i, mut j) = (al.left.start, al.right.start);
        let (mut aligned, mut same, mut opens, mut extends) = (0, 0, 0, 0);
        let (mut anchors, mut idf_sum, mut wl_votes, mut conflict) = (0, 0f32, 0, false);
        for run in &al.path {
            if run.step == Step::Pair {
                aligned += run.len;
                for k in 0..run.len {
                    let (Some(x), Some(y)) = (ops[l].get(i + k), ops[r].get(j + k)) else {
                        continue;
                    };
                    let (tx, ty) = (sem[l].aligned_token(x), sem[r].aligned_token(y));
                    if tx == ty {
                        same += 1;
                        if !sem[l].is_plumbing(x.id) {
                            anchors += 1;
                            idf_sum += idf(sem[l].token(x.id));
                        }
                    } else if family(&x.opcode) == family(&y.opcode)
                        && sem[l].token(x.id) != sem[r].token(y.id)
                    {
                        // Same operation, different operator, comparator,
                        // literal, external target or arity. A changed exit
                        // origin is a substitution, not a conflict.
                        conflict = true;
                    }
                    wl_votes += usize::from(sem[l].wl_label(x) == sem[r].wl_label(y));
                }
            } else {
                opens += 1;
                extends += run.len - 1;
            }
            if run.step != Step::RightOnly {
                i += run.len;
            }
            if run.step != Step::LeftOnly {
                j += run.len;
            }
        }
        let score = al.score as f32;
        pair.x[264..274].copy_from_slice(&[
            score,
            score / lengths[0].max(lengths[1]).max(1) as f32,
            aligned as f32 / lengths[0].max(1) as f32,
            aligned as f32 / lengths[1].max(1) as f32,
            aligned as f32,
            same as f32,
            (aligned - same) as f32,
            opens as f32,
            extends as f32,
            cmp.stats.hits as f32,
        ]);
        pair.valid[264..274].fill(1.);
        pair.x[274..277].copy_from_slice(&[
            anchors as f32,
            if anchors > 0 {
                idf_sum / anchors as f32
            } else {
                0.
            },
            wl_votes as f32,
        ]);
        pair.valid[274..277].fill(1.);
        put(9, f32::from(conflict));
        for i in 0..2 {
            pair.valid[266 + i] = f32::from(lengths[i] > 0);
        }
    }
    LocalFeatures {
        pair,
        span,
        valid,
        reversed,
    }
}

/// Canonical magnitude of a symbolic cost (see [`CANONICAL_N`]) as a finite
/// `f32`; `Unknown` leaves take `unknown` or make the slot null.
fn magnitude(cost: &sci_cost::SymbolicCost, unknown: Option<f64>) -> Option<f32> {
    cost.magnitude_at(CANONICAL_N, unknown)
        .map(|x| x.min(f64::from(f32::MAX)) as f32)
}

/// Free size variables of a cost: summation indices are bound, not sizes.
fn free_variables<'a>(
    cost: &'a sci_cost::SymbolicCost,
    bound: &mut Vec<&'a str>,
    out: &mut BTreeSet<&'a str>,
) {
    use sci_cost::SymbolicCost as C;
    match cost {
        C::Constant(_) | C::Unknown(_) => {}
        C::Variable(name) => {
            if !bound.contains(&name.as_str()) {
                out.insert(name);
            }
        }
        C::Log(inner) => free_variables(inner, bound, out),
        C::Add(terms) | C::Mul(terms) | C::Max(terms) => {
            for term in terms {
                free_variables(term, bound, out);
            }
        }
        C::BoundedSum { var, upper, body } => {
            if let Some(name) = upper.variable_name().filter(|n| !bound.contains(n)) {
                out.insert(name);
            }
            bound.push(var);
            free_variables(body, bound, out);
            bound.pop();
        }
    }
}

pub fn site_row(site: &sci_cost::SiteCost) -> [Option<f32>; 32] {
    use sci_cost::AmplificationKind::{Call, Loop};
    let mut row = [None; 32];
    for (start, kind) in [(0, Loop), (8, Call)] {
        let factors: Vec<_> = site
            .factors
            .iter()
            .filter(|f| f.kind == kind)
            .map(|f| magnitude(&f.factor, None))
            .collect();
        for (k, x) in factors.iter().take(7).enumerate() {
            row[start + k] = *x;
        }
        if factors.len() >= 8 {
            row[start + 7] = factors[7..]
                .iter()
                .copied()
                .product::<Option<f32>>()
                .map(|x| x.min(f32::MAX));
        }
    }
    row[16] = Some(site.loop_path.len() as f32);
    row[17] = Some(site.call_path.len() as f32);
    // A recursive call stands for its recursion tree: activations for time
    // and volume, depth for the live peak unless each activation retains.
    let calls = site
        .recurrence
        .as_ref()
        .and_then(|r| r.calls_at(CANONICAL_N));
    let depth = site
        .recurrence
        .as_ref()
        .and_then(|r| r.depth_at(CANONICAL_N));
    let peak = if site.retained_peak { calls } else { depth };
    for (i, (cost, unknown)) in [
        (&site.intrinsic.cpu, calls),
        (&site.amplified.cpu, calls),
        (&site.amplified.peak_extra_bytes, peak),
        (&site.amplified.cumulative_alloc_bytes, calls),
    ]
    .into_iter()
    .enumerate()
    {
        row[18 + i] = magnitude(cost, unknown);
    }
    row[22] = site
        .intrinsic
        .output_bytes
        .as_ref()
        .and_then(|c| magnitude(c, None));
    // Elements touched per execution: the largest known byte volume over
    // the element size, at least one element.
    let bytes = [
        site.intrinsic.input_bytes.as_ref(),
        site.intrinsic.output_bytes.as_ref(),
        Some(&site.intrinsic.cumulative_alloc_bytes),
    ]
    .into_iter()
    .flatten()
    .filter_map(|c| magnitude(c, None))
    .reduce(f32::max);
    let element = sci_cost::ELEMENT_BYTES as f32;
    row[23] = bytes.map(|b| (b / element).max(1.));
    row[24] = if site.amplified.cpu.is_unknown() {
        calls.map(|_| 1.)
    } else {
        let mut vars = BTreeSet::new();
        free_variables(&site.amplified.cpu, &mut Vec::new(), &mut vars);
        Some(vars.len() as f32)
    };
    row[25] = bytes.map(|_| element);
    row[26] = Some(f32::from(site.copies));
    row[27] = Some(f32::from(site.retained_peak));
    row[28] = Some(f32::from(site.may_alias));
    row[29] = Some(f32::from(site.opaque_symbol.is_some()));
    row[30] = row[29];
    row[31] = Some(f32::from(
        site.catalog_target.is_some() && !site.optimality_gap.is_no_proven_gain(),
    ));
    row
}

/// Sites of a region of `function`: its own sites, then those of every
/// function nested in `span` (closures, recursive helpers), each once, with
/// the call chain from `function` when one is recorded. A module body owns
/// only its own sites.
pub fn region_sites(
    report: &sci_cost::ModuleCostReport,
    function: sci_ir::FnId,
    span: &Span,
) -> Vec<sci_cost::SiteCost> {
    let owner = report.function(function);
    let mut sites: Vec<_> = owner.map_or(&[][..], |s| s.sites.as_slice()).to_vec();
    // Top-level definitions are not nested in the module body.
    if owner.is_none_or(|s| s.name.as_deref() == Some("<module>")) {
        return sites;
    }
    let nested: BTreeSet<_> = report
        .functions
        .iter()
        .filter(|f| f.function != function && span.contains(&f.span))
        .map(|f| f.function)
        .collect();
    if nested.is_empty() {
        return sites;
    }
    // Shortest recorded call chain from `function` to each nested function.
    let mut chains: BTreeMap<sci_ir::FnId, Vec<sci_cost::CallPathFrame>> =
        BTreeMap::from([(function, Vec::new())]);
    let mut frontier = vec![function];
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for caller in frontier {
            for trace in report.call_paths.iter().filter(|t| t.caller == caller) {
                if !nested.contains(&trace.callee) || chains.contains_key(&trace.callee) {
                    continue;
                }
                let mut chain = chains[&caller].clone();
                chain.extend(trace.steps.iter().cloned());
                chains.insert(trace.callee, chain);
                next.push(trace.callee);
            }
        }
        frontier = next;
    }
    let mut seen: BTreeSet<_> = sites.iter().map(|s| (s.function, s.inst)).collect();
    for summary in report
        .functions
        .iter()
        .filter(|f| nested.contains(&f.function))
    {
        for site in &summary.sites {
            if span.contains(&site.span) && seen.insert((site.function, site.inst)) {
                let mut site = site.clone();
                if let Some(chain) = chains.get(&summary.function) {
                    site.call_path = chain.iter().cloned().chain(site.call_path).collect();
                }
                sites.push(site);
            }
        }
    }
    sites
}

pub fn context_row(sites: &[sci_cost::SiteCost]) -> [Option<f32>; 8] {
    let n = sites.len();
    let resolved = sites.iter().filter(|s| s.catalog_target.is_some()).count();
    [
        None,
        None,
        None,
        Some(n as f32),
        None,
        (n > 0).then(|| resolved as f32 / n as f32),
        Some(0.),
        Some(f32::from(n > 0)),
    ]
}

/// Where a site lives, aligned with its `site_row`: never an inference input,
/// only used to map the top `site.onnx` hotspot back to source. Bytes are the
/// half-open UTF-8 range in the extracted source, lines are 1-based and
/// inclusive. `call_path_key` names the inlined call chain (`fn:inst>...`).
pub fn site_span(site: &sci_cost::SiteCost, source: &str) -> Value {
    let line = |byte: u64| {
        let end = usize::try_from(byte).map_or(source.len(), |b| b.min(source.len()));
        source.as_bytes()[..end]
            .iter()
            .filter(|&&c| c == b'\n')
            .count()
            + 1
    };
    let (start, end) = (site.span.start, site.span.end);
    let call_path_key = site
        .call_path
        .iter()
        .map(|frame| format!("{}:{}", frame.function, frame.inst))
        .collect::<Vec<_>>()
        .join(">");
    json!({
        "site_id": format!("f{}.i{}", site.function, site.inst),
        "start_byte": start,
        "end_byte": end,
        "start_line": line(start),
        "end_line": line(end.saturating_sub(1).max(start)),
        "call_path_key": call_path_key,
    })
}

/// Raw nullable arrays accepted by sci_ml_jobs_v2.abi_v2.normalize, plus
/// `site_spans` aligned with `site` (the site.onnx input stays [1, 32]).
/// The cost report is for the query side, even when the pair is reversed.
pub fn extract_features(
    a: Fragment<'_>,
    b: Fragment<'_>,
    cmp: &ChunkComparison,
    report: &sci_cost::ModuleCostReport,
) -> Value {
    let sites = region_sites(report, a.ir.id, a.span);
    let sites = sites.as_slice();
    let source = a.source;
    let f = local_features(a, b, cmp);
    let masked = |row: &[f32], valid: &[f32]| {
        row.iter()
            .zip(valid)
            .map(|(&x, &m)| (m == 1.).then_some(x))
            .collect::<Vec<_>>()
    };
    json!({"abi":2,"version":"F2/2","reversed":f.reversed,"pair":masked(&f.pair.x,&f.pair.valid),"modalities":f.pair.modalities,
        "span":masked(&f.span,&f.valid),"site":sites.iter().map(site_row).collect::<Vec<_>>(),"context":context_row(sites),
        "site_spans":sites.iter().map(|s| site_span(s, source)).collect::<Vec<_>>()})
}
