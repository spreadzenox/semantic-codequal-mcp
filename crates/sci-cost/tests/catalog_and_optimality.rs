use sci_cost::*;
use sci_frontend_py::lower_python;
use sci_ir::ModuleIr;

fn load(name: &str) -> (String, ModuleIr) {
    let path = format!("fixtures/m1_4/{name}.py");
    let source = std::fs::read_to_string(format!("../../{path}"))
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    let module = lower_python(&path, &source);
    (source, module)
}

fn analyze(name: &str) -> ModuleCostReport {
    let (source, module) = load(name);
    analyze_module_with_source(&module, &source)
}

#[test]
fn catalog_is_versioned_and_covers_required_contracts() {
    assert!(!COST_CATALOG_VERSION.is_empty());
    let catalog = SummaryCatalog::new();
    assert_eq!(catalog.version(), COST_CATALOG_VERSION);
    let required = [
        "list.__contains__",
        "tuple.__contains__",
        "set.__contains__",
        "dict.__contains__",
        "re.compile",
        "str.__iadd__",
        "str.join",
        "json.loads",
        "json.dumps",
        "builtins.list",
        "builtins.sorted",
        "numpy.matmul",
        "numpy.sum",
        "numpy.mean",
        "pandas.DataFrame.iterrows",
        "pandas.DataFrame.apply",
        "pandas.concat",
        "polars.LazyFrame.collect",
    ];
    for target in required {
        let entry = catalog
            .lookup(target)
            .unwrap_or_else(|| panic!("missing catalog target {target}"));
        assert!(!entry.preconditions.is_empty(), "{target}: preconditions");
        assert!(!entry.contract_version.is_empty());
        assert!(!entry.id.is_empty());
    }
    assert!(catalog
        .lookup("numpy.matmul")
        .unwrap()
        .preconditions
        .iter()
        .any(|pre| { pre.kind == PreconditionKind::DenseVectorized }));
    assert!(catalog
        .lookup("numpy.matmul")
        .unwrap()
        .preconditions
        .iter()
        .any(|pre| { pre.kind == PreconditionKind::BackendModel }));
    assert!(catalog
        .lookup("numpy.matmul")
        .unwrap()
        .is_optimal_in_class());
    let tuple_entry = catalog.lookup("tuple.__contains__").unwrap();
    assert_eq!(tuple_entry.domain, CatalogDomain::Stdlib);
    assert!(catalog
        .lookup("pandas.concat")
        .unwrap()
        .alternative
        .is_some());
    assert!(catalog
        .lookup("polars.LazyFrame.collect")
        .unwrap()
        .alternative
        .is_some());
}

#[test]
fn list_and_tuple_membership_emit_membership_hotspot_with_preconditions() {
    for (fixture, target) in [
        ("15_membership_list", "list.__contains__"),
        ("16_membership_tuple", "list.__contains__"),
    ] {
        let report = analyze(fixture);
        let function = report.function_by_name("contains").expect("contains");
        assert_eq!(function.cpu.status, CostStatus::Bounded);
        let hotspot = report
            .hotspots
            .iter()
            .find(|hotspot| hotspot.kind == AntiPattern::NestedLinearMembership)
            .unwrap_or_else(|| panic!("{fixture}: membership hotspot"));
        assert_eq!(
            hotspot.rule_id,
            AntiPattern::NestedLinearMembership.rule_id()
        );
        assert_eq!(hotspot.target, target);
        assert_eq!(hotspot.before_class, "O(N*M)");
        assert_eq!(hotspot.after_class, "O(N + M)");
        assert!(matches!(
            hotspot.optimality_gap,
            OptimalityGap::ProvenGain { .. }
        ));
        assert!(hotspot
            .preconditions
            .iter()
            .any(|pre| { pre.kind == PreconditionKind::HashableEquality }));
        assert!(hotspot
            .preconditions
            .iter()
            .any(|pre| { pre.kind == PreconditionKind::StableContainer }));
        assert!(hotspot
            .preconditions
            .iter()
            .any(|pre| { pre.kind == PreconditionKind::NoSharedMutation }));
        assert!(!hotspot.recommendation.is_empty());
        assert!(hotspot
            .amplification_path
            .iter()
            .any(|step| step.kind == AmplificationStepKind::Loop));
        assert!(hotspot
            .amplification_path
            .iter()
            .any(|step| step.kind == AmplificationStepKind::Intrinsic));
        let membership_site = function
            .sites
            .iter()
            .find(|site| site.catalog_target.as_deref() == Some(target))
            .expect("membership site");
        assert!(!membership_site.optimality_gap.is_no_proven_gain());
    }
}

#[test]
fn set_and_dict_membership_are_optimal_zero_false_positives() {
    for fixture in [
        "17_membership_set_optimal",
        "18_membership_dict_optimal",
        "41_set_local_build",
    ] {
        let report = analyze(fixture);
        assert!(
            report
                .hotspots
                .iter()
                .all(|hotspot| hotspot.kind != AntiPattern::NestedLinearMembership),
            "{fixture}: set/dict membership must not be flagged"
        );
        if fixture != "41_set_local_build" {
            assert!(report.hotspots.is_empty(), "{fixture}: no hotspots");
            let function = report.function_by_name("contains").expect("contains");
            assert_eq!(function.cpu.class_label(), "O(N)");
            let site = function
                .sites
                .iter()
                .find(|site| site.catalog_target.as_deref() == Some("set.__contains__"))
                .expect("set membership site");
            assert!(site.optimality_gap.is_no_proven_gain());
        }
    }
}

#[test]
fn regex_compile_in_loop_versus_outside_and_varying_pattern() {
    let report = analyze("19_regex_compile_in_loop");
    let hotspot = report
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::LoopInvariantRegexCompile)
        .expect("regex hotspot");
    assert_eq!(hotspot.target, "re.compile");
    assert!(matches!(
        hotspot.optimality_gap,
        OptimalityGap::ProvenGain { .. }
    ));
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::LoopInvariance));
    assert!(hotspot.recommendation.to_lowercase().contains("hoist"));
    let function = report.function_by_name("scan").expect("scan");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    let site = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("re.compile"))
        .expect("compile site");
    assert!(!site.optimality_gap.is_no_proven_gain());

    let outside = analyze("20_regex_compile_outside_optimal");
    assert!(outside.hotspots.is_empty());
    let function = outside.function_by_name("scan").expect("scan");
    let site = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("re.compile"))
        .expect("compile site");
    assert!(site.optimality_gap.is_no_proven_gain());

    let varying = analyze("40_regex_varying_pattern");
    assert!(
        varying
            .hotspots
            .iter()
            .all(|hotspot| hotspot.kind != AntiPattern::LoopInvariantRegexCompile),
        "pattern depending on loop variable is not loop-invariant"
    );
}

#[test]
fn string_concat_in_loop_quadratic_versus_join_linear() {
    let report = analyze("21_string_concat_in_loop");
    let function = report.function_by_name("build").expect("build");
    assert_eq!(function.cpu.class_label(), "O(N^2)");
    assert_eq!(function.cumulative_alloc_bytes.class_label(), "O(N^2)");
    let hotspot = report
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::StringConcatInLoop)
        .expect("concat hotspot");
    assert_eq!(hotspot.before_class, "O(N^2)");
    assert_eq!(hotspot.after_class, "O(N)");
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::PreserveOrder));
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::NoSharedMutation));
    assert!(hotspot.recommendation.contains("join"));

    let join = analyze("22_string_join_optimal");
    assert!(join.hotspots.is_empty());
    let function = join.function_by_name("build").expect("build");
    let site = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("str.join"))
        .expect("join site");
    assert!(site.optimality_gap.is_no_proven_gain());
    assert_eq!(function.cpu.status, CostStatus::Bounded);
}

#[test]
fn json_contracts_are_recognized_without_hotspots() {
    let report = analyze("23_json_roundtrip");
    let function = report.function_by_name("roundtrip").expect("roundtrip");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert!(function
        .sites
        .iter()
        .any(|site| site.catalog_target.as_deref() == Some("json.dumps")));
    assert!(function
        .sites
        .iter()
        .any(|site| site.catalog_target.as_deref() == Some("json.loads")));
    assert!(function
        .sites
        .iter()
        .filter(|site| site.catalog_target.as_deref() == Some("json.dumps")
            || site.catalog_target.as_deref() == Some("json.loads"))
        .all(|site| site.optimality_gap.is_no_proven_gain()));
    assert!(report.hotspots.is_empty());
}

#[test]
fn loop_copy_patterns_are_flagged_but_single_copy_is_not_on_optimal_path() {
    let list_report = analyze("24_list_copy_in_loop");
    let hotspot = list_report
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::AvoidableLoopCopy)
        .expect("list copy hotspot");
    assert_eq!(hotspot.target, "builtins.list");
    assert_eq!(hotspot.before_class, "O(N*M)");
    assert_eq!(hotspot.after_class, "O(N)");
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::NoSharedMutation));

    let slice_report = analyze("25_slice_copy_in_loop");
    let hotspot = slice_report
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::AvoidableLoopCopy)
        .expect("slice copy hotspot");
    assert_eq!(hotspot.target, "list.__getitem__");
    assert_eq!(hotspot.before_class, "O(N*M)");
    assert_eq!(hotspot.after_class, "O(N)");
}

#[test]
fn sorted_is_recognized_optimal_n_log_n() {
    let report = analyze("26_sorted_optimal");
    assert!(report.hotspots.is_empty());
    let function = report.function_by_name("ordered").expect("ordered");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert_eq!(function.cpu.class_label(), "O(N log N)");
    let site = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("builtins.sorted"))
        .expect("sorted site");
    assert!(site.optimality_gap.is_no_proven_gain());
    assert_eq!(function.cumulative_alloc_bytes.class_label(), "O(N)");
    assert_eq!(function.peak_extra_bytes.class_label(), "O(N)");
}

#[test]
fn numpy_matmul_and_at_are_optimal_in_class_zero_false_positives() {
    for fixture in ["27_numpy_matmul_optimal", "28_numpy_at_optimal"] {
        let report = analyze(fixture);
        assert!(
            report.hotspots.is_empty(),
            "{fixture}: no anti-pattern hotspots"
        );
        let function = report
            .functions
            .iter()
            .find(|function| {
                function.name.as_deref() == Some("matmul")
                    || function.name.as_deref() == Some("matmul_at")
            })
            .expect("matmul function");
        assert_eq!(function.cpu.status, CostStatus::Bounded);
        let class = function.cpu.class_label();
        assert!(
            class.contains("N^") || class.matches('*').count() >= 2,
            "{fixture}: expected multivariate cubic class, got {class}"
        );
        let site = function
            .sites
            .iter()
            .find(|site| site.catalog_target.as_deref() == Some("numpy.matmul"))
            .expect("matmul catalog site");
        assert!(site.optimality_gap.is_no_proven_gain());
        assert!(matches!(
            site.optimality_gap,
            OptimalityGap::NoProvenGain { .. }
        ));
        assert!(site.intrinsic.cpu.class_label() != "O(1)");
        assert!(function.cumulative_alloc_bytes.class_label() != "O(1)");
        assert!(function.output_bytes.is_some());
    }

    // With explicit shape hints, the cost uses named dimensions M, K, N.
    let (source, module) = load("27_numpy_matmul_optimal");
    let options = AnalysisOptions::default()
        .with_shape("a", "M", "K")
        .with_shape("b", "K", "N");
    let report = ModuleCostAnalyzer::with_source_text(&module, &source)
        .with_options(options)
        .analyze();
    let function = report.function_by_name("matmul").expect("matmul");
    let upper = function.cpu.upper.as_ref().unwrap();
    assert!(upper.variables().contains(&"M".to_owned()));
    assert!(upper.variables().contains(&"K".to_owned()));
    assert!(upper.variables().contains(&"N".to_owned()));
    assert!(format!("{upper}").contains('2'));
    assert!(report.hotspots.is_empty());
}

#[test]
fn numpy_reductions_are_optimal_in_class() {
    let report = analyze("29_numpy_sum_optimal");
    assert!(report.hotspots.is_empty());
    let function = report.function_by_name("reduce_sum").expect("reduce_sum");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    let site = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("numpy.sum"))
        .expect("numpy.sum site");
    assert!(site.optimality_gap.is_no_proven_gain());
    assert_eq!(function.cpu.class_label(), "O(N)");
}

#[test]
fn pandas_rowwise_patterns_are_flagged_with_preconditions() {
    let iterrows = analyze("30_pandas_iterrows_loop");
    let hotspot = iterrows
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::RowwiseIterrows)
        .expect("iterrows hotspot");
    assert_eq!(hotspot.target, "pandas.DataFrame.iterrows");
    assert!(matches!(
        hotspot.optimality_gap,
        OptimalityGap::ProvenGain { .. }
    ));
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::Purity));
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::DenseVectorized));
    assert!(hotspot
        .amplification_path
        .iter()
        .any(|step| step.kind == AmplificationStepKind::Loop));
    assert!(hotspot.recommendation.to_lowercase().contains("vector"));

    let apply = analyze("31_pandas_apply_loop");
    let hotspot = apply
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::RowwiseIterrows)
        .expect("apply hotspot");
    assert_eq!(hotspot.target, "pandas.DataFrame.apply");
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::NoSharedMutation));
    assert!(apply
        .hotspots
        .iter()
        .all(|hotspot| hotspot.target != "numpy.sum"));
}

#[test]
fn pandas_concat_and_copy_in_loop_are_flagged() {
    let concat = analyze("32_pandas_concat_loop");
    let function = concat.function_by_name("grow").expect("grow");
    assert_eq!(function.cumulative_alloc_bytes.class_label(), "O(N^2*M)");
    let hotspot = concat
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::RepeatedDfConcat)
        .expect("concat hotspot");
    assert_eq!(hotspot.target, "pandas.concat");
    assert_eq!(hotspot.before_class, "O(N^2*M)");
    assert_eq!(hotspot.after_class, "O(N*M)");
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::IndexOrderDtype));
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::MutabilityAliasing));
    assert!(hotspot.recommendation.contains("pd.concat"));

    let copy = analyze("33_pandas_copy_loop");
    let hotspot = copy
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::AvoidableLoopCopy)
        .expect("copy hotspot");
    assert_eq!(hotspot.target, "pandas.DataFrame.copy");
    assert_eq!(hotspot.before_class, "O(N*M)");
    assert_eq!(hotspot.after_class, "O(N)");
}

#[test]
fn polars_premature_collect_is_flagged_but_lazy_outside_loop_is_optimal() {
    let report = analyze("34_polars_collect_loop");
    let hotspot = report
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::PrematureCollect)
        .expect("collect hotspot");
    assert_eq!(hotspot.target, "polars.LazyFrame.collect");
    assert!(hotspot.before_class != hotspot.after_class);
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::LazyEagerPlan));
    assert!(hotspot.recommendation.contains("collect()"));

    let optimal = analyze("35_polars_lazy_collect_optimal");
    assert!(optimal.hotspots.is_empty());
    let function = optimal.function_by_name("run").expect("run");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    let collect = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("polars.LazyFrame.collect"))
        .expect("collect site");
    assert!(collect.optimality_gap.is_no_proven_gain());
    assert!(function
        .sites
        .iter()
        .any(|site| site.catalog_target.as_deref() == Some("polars.LazyFrame.lazy")));
}

#[test]
fn opaque_calls_forbid_bounded_claim_and_name_symbols() {
    for (fixture, name, reason_fragment) in [
        ("36_opaque_eval", "evaluate", "dynamic evaluation"),
        ("37_dynamic_call", "dynamic", "not statically resolved"),
        (
            "38_opaque_method_call",
            "opaque_method",
            "not statically resolved",
        ),
    ] {
        let report = analyze(fixture);
        let function = report.function_by_name(name).expect(name);
        assert_ne!(
            function.cpu.status,
            CostStatus::Bounded,
            "{fixture}: opaque call may dominate"
        );
        assert!(matches!(
            function.cpu.status,
            CostStatus::Partial | CostStatus::Unknown
        ));
        assert!(!function.opaque_symbols.is_empty(), "{fixture}: symbol id");
        let cpu = function.cpu.upper.as_ref().unwrap();
        assert!(cpu.is_unknown(), "{fixture}: unknown cost");
        let symbols = function.cpu.opaque_symbols();
        assert!(symbols.iter().any(|symbol| !symbol.is_empty()));
        assert!(format!("{cpu}").contains("UNKNOWN"));
        assert!(function
            .cpu
            .unknown_reasons()
            .iter()
            .any(|reason| reason.contains(reason_fragment)));
        let dependency = report
            .opaque_dependencies
            .iter()
            .find(|dependency| dependency.function == function.function)
            .expect("opaque dependency record");
        assert!(!dependency.symbol.is_empty());
        assert_eq!(dependency.symbol, function.opaque_symbols[0]);
        assert!(dependency.affects_cpu);
    }
}

#[test]
fn mixed_known_and_opaque_work_is_partial() {
    let report = analyze("39_mixed_known_and_opaque");
    let function = report.function_by_name("mixed").expect("mixed");
    assert_eq!(function.cpu.status, CostStatus::Partial);
    assert!(!function.opaque_symbols.is_empty());
    assert!(function.cpu.upper.as_ref().unwrap().is_unknown());
    assert!(function
        .cpu
        .unknown_reasons()
        .iter()
        .any(|reason| reason.contains("not statically resolved")));
    assert!(function
        .sites
        .iter()
        .any(|site| site.opaque_symbol.is_some()));
    assert!(function
        .sites
        .iter()
        .any(|site| site.opaque_symbol.is_none() && site.optimality_gap.is_no_proven_gain()));
    // Determinism is required even when abstaining.
    let (source, module) = load("39_mixed_known_and_opaque");
    let first = analyze_module_with_source(&module, &source);
    let second = analyze_module_with_source(&module, &source);
    assert_eq!(
        first.deterministic_fingerprint(),
        second.deterministic_fingerprint()
    );
}

#[test]
fn transitive_membership_hotspot_reports_caller_to_callee_path() {
    let report = analyze("42_transitive_membership");
    let caller = report.function_by_name("caller").expect("caller");
    let hotspot = report
        .hotspots
        .iter()
        .find(|hotspot| {
            hotspot.function == caller.function
                && hotspot.kind == AntiPattern::NestedLinearMembership
        })
        .expect("propagated membership hotspot");
    assert_eq!(hotspot.intrinsic_function, 1);
    assert_eq!(hotspot.before_class, "O(N*M)");
    assert_eq!(hotspot.after_class, "O(N + M)");
    assert!(hotspot
        .amplification_path
        .iter()
        .any(|step| step.kind == AmplificationStepKind::Call && step.function == caller.function));
    assert!(report.call_paths.iter().any(|trace| {
        trace.function_path.first() == Some(&caller.function)
            && trace.function_path.last() == Some(&1)
            && trace.amplified_cpu.class_label() == "O(N*M)"
    }));
}

#[test]
fn builtin_bounds_require_a_known_target() {
    let catalog = SummaryCatalog::new();
    assert_eq!(
        entry_bounds(catalog.lookup("builtins.sum").unwrap())
            .0
            .class_label(),
        "O(N)"
    );
    assert!(catalog.lookup_method("get", None, Some("dict")).is_some());
    assert!(catalog
        .lookup_method("get", Some("requests"), None)
        .is_none());
    for (call, opaque) in [
        ("ord('a')", false),
        ("max(xs)", false),
        ("open(xs)", true),
        ("exec(xs)", true),
        ("vendor.run(xs)", true),
    ] {
        let source = format!("def f(xs):\n    return {call}\n");
        let module = lower_python("test.py", &source);
        let report = analyze_module_with_source(&module, &source);
        assert_eq!(!report.opaque_dependencies.is_empty(), opaque, "{call}");
    }
}

#[test]
fn product_constructor_is_lazy_and_collected_tuples_include_arity() {
    let source = "def f(xs):\n    from itertools import product\n    return list(product((0, 1), repeat=len(xs)))\n";
    let report = analyze_module_with_source(&lower_python("test.py", source), source);
    let summary = report.function_by_name("f").unwrap();
    assert!(
        report.opaque_dependencies.is_empty(),
        "{:?}",
        report.opaque_dependencies
    );
    let cost = |target: &str| {
        &summary
            .sites
            .iter()
            .find(|site| site.catalog_target.as_deref() == Some(target))
            .unwrap()
            .intrinsic
    };
    let constructor = cost("itertools.product");
    assert!(constructor.cpu.contains_variable("pool_elements"));
    assert!(!constructor.cpu.contains_variable("product_count"));
    let list = cost("builtins.list");
    for term in ["product_count", "product_arity"] {
        assert!(list.cpu.contains_variable(term));
        assert!(list.peak_extra_bytes.contains_variable(term));
    }
}

#[test]
fn default_string_encoding_requires_a_string_and_no_custom_codec() {
    for (expr, opaque) in [
        ("str(x + 4).encode()", false),
        ("'abc'.encode()", false),
        ("str(x).encode(codec)", true),
        ("x.encode()", true),
        ("product(x)", true),
        ("remote.product(x)", true),
    ] {
        let source = format!("def f(x, codec):\n    return {expr}\n");
        let report = analyze_module_with_source(&lower_python("test.py", &source), &source);
        assert_eq!(!report.opaque_dependencies.is_empty(), opaque, "{expr}");
        if !opaque {
            let sites = &report.function_by_name("f").unwrap().sites;
            let encoding = sites
                .iter()
                .find(|s| s.catalog_target.as_deref() == Some("str.encode"))
                .unwrap();
            assert_eq!(encoding.intrinsic.cpu.class_label(), "O(N)");
            assert_eq!(encoding.intrinsic.peak_extra_bytes.class_label(), "O(N)");
        }
    }
}

#[test]
fn loop_variant_and_constant_small_slices_suppress_loop_copy_noise() {
    let source = "\
def parse_imap(query):
    criteria = ['UNSEEN']
    for token in query.split():
        if token.startswith('newer_than:'):
            span = token[len('newer_than:'):]
            if span.endswith('d') and span[:-1].isdigit():
                criteria.append(int(span[:-1]))
    return criteria

def fixed_slices(text, n):
    out = []
    for i in range(n):
        out.append(text[:8])
        out.append(text[2:10])
        out.append(text[-4:])
    return out
";
    let report = analyze_module_with_source(&lower_python("email_smtp.py", source), source);
    let copies: Vec<_> = report
        .hotspots
        .iter()
        .filter(|h| h.kind == AntiPattern::AvoidableLoopCopy)
        .collect();
    assert!(
        copies.is_empty(),
        "unexpected AvoidableLoopCopy hotspots: {copies:?}"
    );
}

fn hotspot_texts(source: &str, kind: AntiPattern) -> Vec<String> {
    let report = analyze_module_with_source(&lower_python("pieces.py", source), source);
    report
        .hotspots
        .iter()
        .filter(|hotspot| hotspot.kind == kind)
        .map(|hotspot| {
            let span = &hotspot.intrinsic_span;
            source[span.start as usize..span.end as usize].to_string()
        })
        .collect()
}

#[test]
fn a_piece_cut_anew_on_each_iteration_is_not_an_avoidable_copy() {
    let source = "\
def pieces(text, spans, items: list, table: dict, n):
    out = []
    position = 0
    for start, end in spans:
        out.append(text[position:start])
        position = end
        out.append(text[start : start + 4])
        out.append(tuple(int(part) for part in text.split('.')))
        out.append(list(text.split(',')))
        out.append(list(end))
        out.append(items[1:])
        out.append(list(items))
        out.append(list(table.keys()))
        out.append(items[-n:])
        for inner in range(n):
            out.append(text[position:start])
            out.append(text[inner:])
    return out

def drain(rest: list, acc: list):
    while rest:
        acc = list(acc) + [rest[0]]
        rest = rest[1:]
    return acc
";
    // What stays is the same copy made again on every pass: a slice with
    // fixed bounds, a whole container, a view of a dictionary nobody rebinds,
    // in the inner loop a piece that only the outer loop moves, and the
    // quadratic cases where the loop copies what it carries.
    assert_eq!(
        hotspot_texts(source, AntiPattern::AvoidableLoopCopy),
        [
            "items[1:]",
            "list(items)",
            "list(table.keys())",
            "items[-n:]",
            "text[position:start]",
            "list(acc)",
            "rest[1:]",
        ]
    );
}

#[test]
fn an_index_with_one_part_per_axis_is_not_a_list_copy() {
    let source = "\
def columns(grid, rows: list, n):
    total = 0
    for k in range(n):
        total += grid[:, k].sum() + grid[1:, :, k].max()
        total += len(rows[1:])
    return total
";
    // A list takes no index with a comma: `grid[:, k]` reads an array, which
    // answers with a view. The plain slice of the list is still a copy.
    assert_eq!(
        hotspot_texts(source, AntiPattern::AvoidableLoopCopy),
        ["rows[1:]"]
    );
}

#[test]
fn a_slice_inside_an_index_and_a_list_made_in_the_loop_are_not_repeated_copies() {
    let source = "\
def batches(points, order, tokens, spans, items: list):
    out = []
    for k in range(0, len(order), 64):
        out.append(points[order[k : k + 64]])
    for left, right in spans:
        params = [t for t in tokens[left:right] if t]
        pair = [left, right]
        out.append(params[2:] + pair[1:] + items[1:])
        for token in tokens:
            out.append(params[1:])
    return out

def two_opt(order, length):
    best = list(order)
    best_length = length(best)
    improved = True
    while improved:
        improved = False
        for i in range(len(best) - 1):
            for j in range(i + 2, len(best)):
                candidate = best[: i + 1] + best[j + 1 :]
                value = length(candidate)
                if value < best_length:
                    best, best_length = candidate, value
                    improved = True
    return best, best_length
";
    // `points[...]` has no slice of its own, the inner one moves with `k`;
    // `params` and `pair` are new lists at each pass. `items` is not, and in
    // the inner loop neither is `params`, made once per pass of the outer
    // one. A list carried around the loop by a pair assignment stays too.
    assert_eq!(
        hotspot_texts(source, AntiPattern::AvoidableLoopCopy),
        ["items[1:]", "params[1:]", "best[: i + 1]"]
    );
}

#[test]
fn membership_in_a_display_written_at_the_test_is_not_a_hotspot() {
    let source = "\
def kinds(rows, seen: list):
    out = []
    allowed = ['a', 'b']
    for row in rows:
        if row.kind in ('a', 'b'):
            out.append(row)
        if row.name not in [row.first, row.last]:
            out.append(row)
        if row in seen:
            out.append(row)
        if row.kind in allowed:
            out.append(row)
    return out
";
    assert_eq!(
        hotspot_texts(source, AntiPattern::NestedLinearMembership),
        ["row in seen", "row.kind in allowed"]
    );
}
