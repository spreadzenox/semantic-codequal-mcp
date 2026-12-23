//! ABI v2 feature extraction; requires the optional `ml` feature.
#![cfg(feature = "ml")]

use sci_core::ml::features::{extract_features, Fragment};
use sci_core::ml::status_for_model_dir;

#[test]
fn nullable_features_follow_abi_and_are_symmetric() {
    let source = "def f(x):\n    return x * 7\n\ndef g(z):\n    return z * 9\n";
    let module = sci_frontend_py::lower_python("test.py", source);
    let report = sci_cost::ModuleCostAnalyzer::with_source_text(&module, source).analyze();
    let row = |i: usize, j: usize| {
        let fragment = |k: usize| {
            let ir = &module.functions[k];
            Fragment {
                ir,
                source,
                span: &ir.span,
                projections: &[],
            }
        };
        let (a, b) = (fragment(i), fragment(j));
        let cmp = sci_blast::compare_chunks(a.ir, a.span, b.ir, b.span).unwrap();
        extract_features(a, b, &cmp, &report)
    };
    let (a, b) = (row(1, 2), row(2, 1));
    for (key, n) in [("pair", 328), ("span", 16), ("context", 8)] {
        assert_eq!(a[key].as_array().unwrap().len(), n);
    }
    assert_eq!(a["pair"], b["pair"]);
    assert_eq!(a["span"], b["span"]);
    assert_ne!(a["reversed"], b["reversed"]);
    assert!(a["pair"][256].is_null());
    assert!(a["site"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s.as_array().unwrap().len() == 32));
}

#[test]
fn corrupted_v2_reports_unavailable() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ml/v2_valid");
    let temp = tempfile::tempdir().unwrap();
    for file in sci_ml::v2::V2_FILES.into_iter().chain(["manifest.json"]) {
        std::fs::copy(root.join(file), temp.path().join(file)).unwrap();
    }
    assert!(status_for_model_dir(temp.path()).ml_available);
    std::fs::write(temp.path().join("span.onnx"), b"invalid").unwrap();
    assert!(!status_for_model_dir(temp.path()).ml_available);
}

#[test]
fn site_spans_align_with_site_rows() {
    let source = "def f(xs):\n    s = \"\"\n    for x in xs:\n        s += str(x)\n    return s\n";
    let module = sci_frontend_py::lower_python("test.py", source);
    let report = sci_cost::ModuleCostAnalyzer::with_source_text(&module, source).analyze();
    let ir = &module.functions[1];
    let fragment = || Fragment {
        ir,
        source,
        span: &ir.span,
        projections: &[],
    };
    let cmp = sci_blast::compare_chunks(ir, &ir.span, ir, &ir.span).unwrap();
    let row = extract_features(fragment(), fragment(), &cmp, &report);
    let sites = row["site"].as_array().unwrap();
    let spans = row["site_spans"].as_array().unwrap();
    assert!(!sites.is_empty());
    assert_eq!(sites.len(), spans.len());
    let mut ids = std::collections::BTreeSet::new();
    let mut loop_body = false;
    for span in spans {
        let (start, end) = (
            span["start_byte"].as_u64().unwrap() as usize,
            span["end_byte"].as_u64().unwrap() as usize,
        );
        assert!(start <= end && end <= source.len());
        assert!(ir.span.start as usize <= start && end <= ir.span.end as usize);
        let (first, last) = (
            span["start_line"].as_u64().unwrap() as usize,
            span["end_line"].as_u64().unwrap() as usize,
        );
        assert_eq!(first, source[..start].matches('\n').count() + 1);
        assert!(first <= last);
        assert!(span["call_path_key"].is_string());
        assert!(ids.insert(span["site_id"].as_str().unwrap().to_owned()));
        loop_body |= first == 4;
    }
    assert!(
        loop_body,
        "the string concatenation in the loop is a site: {spans:?}"
    );
}

/// F2/2 row of the first `left` function against `right`, both by name.
fn named_pair(source: &str, left: &str, right: &str) -> serde_json::Value {
    let module = sci_frontend_py::lower_python("test.py", source);
    let report = sci_cost::ModuleCostAnalyzer::with_source_text(&module, source).analyze();
    let fragment = |name: &str| {
        let id = report.function_by_name(name).expect(name).function;
        let ir = module.functions.iter().find(|f| f.id == id).unwrap();
        Fragment {
            ir,
            source,
            span: &ir.span,
            projections: &[],
        }
    };
    let (a, b) = (fragment(left), fragment(right));
    let cmp = sci_blast::compare_chunks(a.ir, a.span, b.ir, b.span).unwrap();
    extract_features(a, b, &cmp, &report)
}

const BASE: &str = "def base(xs, limit):
    total = 0
    for x in xs:
        if x < limit:
            total = total + x
        else:
            total = total - 1
    return total
";

/// Same body as `BASE` under another name, with `edit` applied.
fn variant(name: &str, edit: impl Fn(String) -> String) -> String {
    edit(BASE.replace("def base(", &format!("def {name}(")))
}

/// (identities, substitutions, opcodes, cfg, def_use, exits) and the
/// external conflict flag of `base` against `name`.
fn hard_negative_view(source: &str, name: &str) -> ([f64; 6], f64) {
    let row = named_pair(source, "base", name);
    let pair = |i: usize| row["pair"][i].as_f64().unwrap();
    for i in 274..277 {
        assert!(row["pair"][i].is_number(), "anchors/idf/wl {i} are filled");
    }
    assert!(row["span"][4].is_number() && row["span"][5].is_number());
    (
        [
            pair(269),
            pair(270),
            pair(283),
            pair(286),
            pair(289),
            pair(301),
        ],
        row["span"][9].as_f64().expect("external_conflict"),
    )
}

#[test]
fn hard_negatives_are_distinct_from_equivalents() {
    let rename = |s: String| {
        s.replace("xs", "values")
            .replace("limit", "bound")
            .replace("total", "acc")
            .replace(" x", " v")
    };
    let equivalents = [
        // Type-2: consistent renaming.
        variant("type2", rename),
        // Type-2 with a commuted pure operand order (N3).
        variant("commuted", |s| {
            rename(s).replace("acc = acc + v", "acc = v + acc")
        }),
        // Type-3: an inserted statement.
        variant("type3", |s| {
            rename(s).replace("    acc = 0\n", "    acc = 0\n    seen = len(values)\n")
        }),
        // Type-4: same semantics, other syntax.
        "def type4(values, bound):\n    return sum(v if v < bound else -1 for v in values)\n"
            .to_owned(),
    ];
    let negatives = [
        variant("comparison", |s| s.replace("x < limit", "x <= limit")),
        variant("operator", |s| s.replace("total + x", "total - x")),
        variant("off_by_one", |s| s.replace("total = 0", "total = 1")),
        variant("branch_swap", |s| {
            s.replace("total = total + x", "@")
                .replace("total = total - 1", "total = total + x")
                .replace('@', "total = total - 1")
        }),
        variant("returned", |s| s.replace("return total", "return limit")),
    ];
    let names = |sources: &[String]| -> Vec<String> {
        sources
            .iter()
            .map(|s| s[4..s.find('(').unwrap()].to_owned())
            .collect()
    };
    let source = [BASE.to_owned()]
        .into_iter()
        .chain(equivalents.iter().cloned())
        .chain(negatives.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n");
    let a: Vec<_> = names(&equivalents)
        .iter()
        .map(|n| hard_negative_view(&source, n))
        .collect();
    let d: Vec<_> = names(&negatives)
        .iter()
        .map(|n| hard_negative_view(&source, n))
        .collect();

    // Renamings and commuted operands are invisible to fine tokens.
    for (view, conflict) in &a[..2] {
        assert_eq!(view[1], 0., "no substitution: {view:?}");
        assert_eq!(view[0], 26., "every aligned position agrees: {view:?}");
        assert_eq!(&view[2..], &[1.; 4], "alpha-invariant bags: {view:?}");
        assert_eq!(*conflict, 0.);
    }
    // Syntactic equivalents never substitute: insertions are gaps.
    for (view, _) in &a[..3] {
        assert_eq!(view[1], 0., "{view:?}");
    }
    // No equivalent, Type-4 included, conflicts on an aligned operation.
    for (view, conflict) in &a {
        assert_eq!(*conflict, 0., "{view:?}");
    }
    for (name, (view, conflict)) in names(&negatives).iter().zip(&d) {
        assert!(view[1] >= 1., "{name} substitutes: {view:?}");
        assert!(
            view[2..].iter().any(|s| *s < 1.),
            "{name} leaves a trace in opcodes/cfg/def-use/exits: {view:?}"
        );
        for (other, _) in &a {
            assert_ne!(view, other, "{name} differs from every equivalent");
        }
        let expected = f64::from(name != "returned");
        assert_eq!(*conflict, expected, "{name} conflict");
    }
    // The exact comparator, operator and literal are what differ.
    assert!(d[0].0[2] < 1. && d[1].0[2] < 1. && d[2].0[2] < 1.);
    // A swapped branch keeps the same instructions but not the same CFG.
    assert_eq!(d[3].0[2], 1.);
    assert!(d[3].0[3] < 1.);
    // A changed return keeps opcodes but not the exits.
    assert!(d[4].0[5] < 1.);
}

fn site_rows(source: &str, name: &str) -> Vec<Vec<Option<f64>>> {
    let row = named_pair(source, name, name);
    let rows = row["site"].as_array().unwrap();
    assert_eq!(rows.len(), row["site_spans"].as_array().unwrap().len());
    rows.iter()
        .map(|r| r.as_array().unwrap().iter().map(|x| x.as_f64()).collect())
        .collect()
}

#[test]
fn complexity_classes_order_real_site_rows() {
    let source = "import functools

def c_const(x):
    return x + 1

def c_log(n):
    if n <= 1:
        return 0
    return c_log(n // 2) + 1

def c_lin(xs):
    total = 0
    for x in xs:
        total += x
    return total

def c_nlogn(xs):
    return sorted(xs)

def c_quad(xs):
    count = 0
    for a in xs:
        for b in xs:
            count += 1
    return count

def c_cube(xs):
    count = 0
    for a in xs:
        for b in xs:
            for c in xs:
                count += 1
    return count

def c_exp(n):
    if n <= 1:
        return 1
    return c_exp(n - 1) + c_exp(n - 2)
";
    let mut previous = 0.;
    for (name, expected) in [
        ("c_const", 1.),
        ("c_log", 2f64.ln().recip() * 100f64.ln()),
        ("c_lin", 100.),
        ("c_nlogn", 100. * 100f64.ln()),
        ("c_quad", 1e4),
        ("c_cube", 1e6),
        ("c_exp", 2f64.powi(30)),
    ] {
        let rows = site_rows(source, name);
        let top = rows
            .iter()
            .max_by(|x, y| x[19].unwrap_or(-1.).total_cmp(&y[19].unwrap_or(-1.)))
            .unwrap_or_else(|| panic!("{name} has sites"));
        for k in 18..22 {
            assert!(
                top[k].is_some_and(f64::is_finite),
                "{name} site[{k}]: {top:?}"
            );
        }
        let amplified = top[19].unwrap();
        assert!(
            (amplified / expected - 1.).abs() < 1e-3,
            "{name}: {amplified} vs {expected}"
        );
        assert!(amplified > previous, "{name} is above the previous class");
        previous = amplified;
    }
}

#[test]
fn symbolic_classes_give_ordered_cpu_and_peak_magnitudes() {
    use sci_cost::{
        AmplifiedCost, IntrinsicCost, OptimalityGap, Recurrence, Shrink, SiteCost,
        SymbolicCost as C,
    };
    let n = || C::Variable("n".into());
    let unknown = || C::unknown("recursive call cycle", None);
    let classes: [(C, Option<Recurrence>); 7] = [
        (C::Constant(1), None),
        (C::log(n()), None),
        (n(), None),
        (C::mul([n(), C::log(n())]), None),
        (C::mul([n(), n()]), None),
        (C::mul([n(), n(), n()]), None),
        (
            unknown(),
            Some(Recurrence {
                branches: 2,
                shrink: Some(Shrink::Subtract(1)),
            }),
        ),
    ];
    let site = |cost: &C, recurrence: &Option<Recurrence>| SiteCost {
        function: 1,
        inst: 0,
        opcode: "py.call".into(),
        span: sci_ir::Span {
            file: 0,
            start: 0,
            end: 1,
        },
        intrinsic: IntrinsicCost::new(cost.clone(), cost.clone(), cost.clone()),
        amplified: AmplifiedCost {
            cpu: cost.clone(),
            cumulative_alloc_bytes: cost.clone(),
            peak_extra_bytes: cost.clone(),
            input_bytes: None,
            output_bytes: None,
        },
        loop_path: vec![],
        loop_bounds: vec![],
        factors: vec![],
        call_path: vec![],
        // Every activation of the exponential tree retains its allocation.
        retained_peak: recurrence.is_some(),
        opaque_symbol: None,
        catalog_target: None,
        optimality_gap: OptimalityGap::no_proven_gain("test"),
        recurrence: recurrence.clone(),
        copies: false,
        may_alias: false,
    };
    let rows: Vec<_> = classes
        .iter()
        .map(|(cost, rec)| sci_core::ml::features::site_row(&site(cost, rec)))
        .collect();
    let expected = [1., 4.605, 100., 460.5, 1e4, 1e6, 1.0737e9];
    for (row, want) in rows.iter().zip(expected) {
        for (k, x) in row.iter().enumerate().take(22).skip(18) {
            let x = x.expect("bounded classes are never null");
            assert!(x.is_finite() && x > 0., "site[{k}] = {x}");
            assert!((f64::from(x) / want - 1.).abs() < 1e-3, "{x} vs {want}");
        }
    }
    for k in 18..22 {
        for pair in rows.windows(2) {
            assert!(pair[0][k] < pair[1][k], "site[{k}] is strictly ordered");
        }
    }
    // Unbounded recursion stays unknown: nothing is fabricated.
    let unbounded = Some(Recurrence {
        branches: 2,
        shrink: None,
    });
    let row = sci_core::ml::features::site_row(&site(&unknown(), &unbounded));
    assert!(row[18..22].iter().all(Option::is_none));
    assert!(
        sci_core::ml::features::site_row(&site(&unknown(), &None))[18..22]
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn nested_recursive_helper_emits_its_site_spans() {
    let source = "def outer(data):
    n = max(0, int(data[\"n\"]))
    modulus = 1000000007
    def fib(k):
        if k <= 1:
            return 1
        return (fib(k - 1) + fib(k - 2)) % modulus
    return fib(n)
";
    let row = named_pair(source, "outer", "outer");
    let spans = row["site_spans"].as_array().unwrap();
    let sites = row["site"].as_array().unwrap();
    assert_eq!(spans.len(), sites.len());
    let def_start = source.find("    def fib").unwrap() + 4;
    let def_end = source.find("\n    return fib(n)").unwrap();
    let mut ids = std::collections::BTreeSet::new();
    let mut recursive = Vec::new();
    for (span, site) in spans.iter().zip(sites) {
        assert!(ids.insert(span["site_id"].as_str().unwrap().to_owned()));
        let (start, end) = (
            span["start_byte"].as_u64().unwrap() as usize,
            span["end_byte"].as_u64().unwrap() as usize,
        );
        assert_eq!(
            span["start_line"].as_u64().unwrap() as usize,
            source[..start].matches('\n').count() + 1
        );
        assert_eq!(
            span["end_line"].as_u64().unwrap() as usize,
            source[..end.saturating_sub(1).max(start)]
                .matches('\n')
                .count()
                + 1
        );
        if def_start <= start
            && end <= def_end
            && matches!(&source[start..end], "fib(k - 1)" | "fib(k - 2)")
        {
            recursive.push((span.clone(), site.clone()));
        }
    }
    assert_eq!(
        recursive.len(),
        2,
        "both recursive calls are sites: {spans:?}"
    );
    let call = source.rfind("fib(n)").unwrap() as u64;
    let outer_call = spans
        .iter()
        .find(|s| s["start_byte"] == call)
        .expect("the call from outer is a site");
    for (span, site) in &recursive {
        assert_eq!(span["start_line"], 7);
        // Reached from outer through its `fib(n)` call.
        let key = span["call_path_key"].as_str().unwrap();
        let outer_inst = outer_call["site_id"].as_str().unwrap().split(".i").nth(1);
        assert_eq!(key.split(':').nth(1), outer_inst, "{key}");
        assert_eq!(site[17], 1.);
        // An exponential recursion tree, not an unknown.
        assert!(site[19].as_f64().unwrap() > 1e8);
    }
}

#[test]
fn v2_fixture_bundle_still_scores_cost_and_span() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ml/v2_valid");
    let bundle = sci_ml::ModelBundle::load(&root).expect("v2 fixture loads");
    assert_eq!(bundle.abi(), 2);
    let source = "def outer(xs):\n    def fib(k):\n        if k <= 1:\n            return 1\n        return fib(k - 1) + fib(k - 2)\n    out = []\n    for x in xs:\n        out = out + [fib(x)]\n    return out\n";
    let module = sci_frontend_py::lower_python("test.py", source);
    let report = sci_cost::ModuleCostAnalyzer::with_source_text(&module, source).analyze();
    let id = report.function_by_name("outer").unwrap().function;
    let ir = module.functions.iter().find(|f| f.id == id).unwrap();
    let features = sci_core::ml::build_cost_features(ir, &report, &bundle);
    assert!(features.context[3] >= 4., "nested sites are pooled");
    assert!(features.pooled.iter().all(|x| x.is_finite()));
    let input = sci_ml::CostInput::new(
        features.pooled,
        features.context,
        features.valid,
        features.opaque_dominant,
    );
    assert!(bundle.predict_cost(&input).is_some());
    let fragment = || Fragment {
        ir,
        source,
        span: &ir.span,
        projections: &[],
    };
    let cmp = sci_blast::compare_chunks(ir, &ir.span, ir, &ir.span).unwrap();
    let raw = sci_core::ml::features::local_features(fragment(), fragment(), &cmp);
    assert!(bundle
        .predict_span_checked(&raw.pair.to_pair_view(), &raw.span, &raw.valid)
        .is_ok());
}

#[test]
fn intra_function_spans_compare_their_own_instructions() {
    let source = "def f(x, limit):
    a = x + 1 < limit
    b = x + 1 <= limit
    c = x + 1 < limit
    return a, b, c
";
    let module = sci_frontend_py::lower_python("test.py", source);
    let report = sci_cost::ModuleCostAnalyzer::with_source_text(&module, source).analyze();
    let id = report.function_by_name("f").unwrap().function;
    let ir = module.functions.iter().find(|f| f.id == id).unwrap();
    let line = |text: &str| {
        let start = source.find(text).unwrap() as u64;
        sci_ir::Span {
            file: 0,
            start,
            end: start + text.len() as u64,
        }
    };
    let spans = [
        line("a = x + 1 < limit"),
        line("b = x + 1 <= limit"),
        line("c = x + 1 < limit"),
    ];
    let row = |i: usize, j: usize| {
        let fragment = |span| Fragment {
            ir,
            source,
            span,
            projections: &[],
        };
        let cmp = sci_blast::compare_chunks(ir, &spans[i], ir, &spans[j]).unwrap();
        extract_features(fragment(&spans[i]), fragment(&spans[j]), &cmp, &report)
    };
    let (same, mutated) = (row(0, 2), row(0, 1));
    for k in [283, 286, 289] {
        assert_eq!(same["pair"][k], 1., "pair[{k}] of equal spans");
    }
    assert!(
        [283, 286, 289]
            .iter()
            .any(|k| mutated["pair"][*k].as_f64().unwrap() < 1.),
        "a comparator change shows inside the spans: {:?}",
        &mutated["pair"].as_array().unwrap()[283..292]
    );
}

#[test]
fn runtime_opacity_preserves_dynamic_and_external_calls() {
    for (expr, opaque) in [
        ("sum(range(abs(x)))", false),
        ("ord('x')", false),
        ("round(x)", false),
        ("values.get(x)", false),
        ("text.strip()", false),
        ("math.sqrt(x)", false),
        ("bisect_right(xs,x)", false),
        ("open(x)", true),
        ("print(x)", true),
        ("eval(x)", true),
        ("exec(x)", true),
        ("getattr(x,'v')", true),
        ("setattr(x,'v',1)", true),
        ("remote(x)", true),
        ("requests.get(x)", true),
        ("client.get(x)", true),
        ("client.sqrt(math.pi)", true),
        ("dataset.add(x)", true),
        ("client.append(x)", true),
        ("client.sort(x)", true),
        ("client.join(x)", true),
        ("xs.sort()", false),
        ("out.extend(xs)", false),
        ("named.append(x)", false),
        ("'abc'.upper()", false),
        ("queue.popleft()", false),
        ("client.sum(x)", true),
        ("os.system(x)", true),
    ] {
        let source = format!(
            "import math\nfrom bisect import bisect_right\n\
             def f(x, values: dict, text: str, xs: list, queue: collections.deque, dataset: Dataset):\n    out, i = [], 0\n    named: list[int] = []\n    return {expr}\n"
        );
        let module = sci_frontend_py::lower_python("test.py", &source);
        let report = sci_cost::analyze_module_with_source(&module, &source);
        let ir = module
            .functions
            .iter()
            .find(|f| f.id == report.function_by_name("f").unwrap().function)
            .unwrap();
        assert_eq!(
            sci_core::ml::static_opaque_dominant(ir, &report),
            opaque,
            "{expr}: {:?}",
            report.opaque_dependencies
        );
    }
}
