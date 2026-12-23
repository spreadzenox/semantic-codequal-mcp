use sci_cost::*;
use sci_frontend_py::lower_python;
use sci_ir::*;

fn load(name: &str) -> (String, ModuleIr) {
    let path = format!("fixtures/m1_4/{name}.py");
    let source = std::fs::read_to_string(format!("../../{path}"))
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    let module = lower_python(&path, &source);
    assert!(
        sci_ir::validate(&module).is_ok(),
        "{name}: lowered IR must validate"
    );
    (source, module)
}

fn analyze(name: &str) -> ModuleCostReport {
    let (source, module) = load(name);
    analyze_module_with_source(&module, &source)
}

#[test]
fn simple_loop_is_linear_bounded() {
    let report = analyze("01_simple_sum");
    let function = report.function_by_name("total").expect("total");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert_eq!(function.cpu.class_label(), "O(N)");
    assert!(function.cpu.variables.contains(&"n".to_owned()));
    assert_eq!(function.loop_tree.regions.len(), 1);
    let region = &function.loop_tree.regions[0];
    assert_eq!(region.kind, LoopKind::ForRange);
    assert!(region.reducible);
    assert_eq!(region.bound, BoundExpr::Param("n".into()));
    assert_eq!(region.induction_var.as_deref(), Some("i"));
    assert!(function.sites.iter().any(|site| {
        site.intrinsic.cpu == SymbolicCost::Constant(1)
            && site.amplified.cpu.class_label() == "O(N)"
    }));
}

#[test]
fn nested_rectangular_loop_is_n_times_m() {
    let report = analyze("02_nested_rect");
    let function = report.function_by_name("nested").expect("nested");
    assert_eq!(function.cpu.class_label(), "O(N*M)");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert_eq!(function.loop_tree.regions.len(), 2);
    assert_eq!(
        function.loop_tree.regions[0].bound,
        BoundExpr::Param("n".into())
    );
    assert_eq!(
        function.loop_tree.regions[1].bound,
        BoundExpr::Param("m".into())
    );
    assert_eq!(function.loop_tree.regions[0].depth, 0);
    assert_eq!(function.loop_tree.regions[1].depth, 1);
}

#[test]
fn dependent_triangular_loop_keeps_symbolic_sum_and_quadratic_class() {
    let report = analyze("03_dependent_triangle");
    let function = report.function_by_name("triangle").expect("triangle");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert_eq!(function.cpu.class_label(), "O(N^2)");
    let inner = &function.loop_tree.regions[1];
    assert_eq!(inner.bound, BoundExpr::Dependent("i".into()));
    let cpu = function.cpu.upper.as_ref().unwrap();
    assert!(
        format!("{cpu}").contains("sum_{i < n}"),
        "expected symbolic nested sum, got {cpu}"
    );
    let amplified_site = function
        .sites
        .iter()
        .find(|site| site.opcode == "py.inplace.+=")
        .expect("increment site");
    assert_eq!(amplified_site.amplified.cpu.class_label(), "O(N^2)");
}

#[test]
fn triple_dependent_loop_is_cubic() {
    let report = analyze("04_triple_dependent");
    let function = report.function_by_name("tetra").expect("tetra");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert_eq!(function.cpu.class_label(), "O(N^3)");
    assert_eq!(function.loop_tree.regions.len(), 3);
    assert_eq!(
        function.loop_tree.regions[2].bound,
        BoundExpr::Dependent("j".into())
    );
}

#[test]
fn while_loop_has_unknown_bound_and_status() {
    let report = analyze("05_while_unknown");
    let function = report.function_by_name("countdown").expect("countdown");
    assert_eq!(function.cpu.status, CostStatus::Unknown);
    assert_eq!(function.cumulative_alloc_bytes.status, CostStatus::Unknown);
    let region = &function.loop_tree.regions[0];
    assert_eq!(region.kind, LoopKind::While);
    assert!(region.bound.is_unknown());
    assert!(function.loop_tree.has_unknown_bounds());
    assert!(function
        .cpu
        .unknown_reasons()
        .iter()
        .any(|reason| reason.contains("unknown loop bound")));
}

#[test]
fn constant_range_loop_is_bounded_constant() {
    let report = analyze("06_range_constant");
    let function = report.function_by_name("fixed").expect("fixed");
    assert_eq!(function.cpu.status, CostStatus::Bounded);
    assert_eq!(function.cpu.class_label(), "O(1)");
    assert_eq!(function.loop_tree.regions[0].bound, BoundExpr::Constant(8));
}

#[test]
fn iterable_loop_uses_len_of_parameter() {
    let report = analyze("07_for_iterable");
    let function = report.function_by_name("walk").expect("walk");
    assert_eq!(
        function.loop_tree.regions[0].bound,
        BoundExpr::LenOf("items".into())
    );
    assert_eq!(function.cpu.class_label(), "O(N)");
    assert!(function.input_bytes.is_some());
}

#[test]
fn recursion_and_mutual_recursion_are_unknown() {
    let report = analyze("10_recursive_linear");
    let function = report.function_by_name("rec").expect("rec");
    assert_eq!(function.cpu.status, CostStatus::Unknown);
    assert!(function.recursion_cycle);
    assert_eq!(report.recursion_cycles, vec![vec![1]]);
    assert!(function
        .cpu
        .unknown_reasons()
        .iter()
        .any(|reason| reason.contains("recursive")));

    let report = analyze("11_mutual_recursion");
    assert_eq!(report.recursion_cycles, vec![vec![1, 2]]);
    for name in ["even", "odd"] {
        let function = report.function_by_name(name).expect(name);
        assert_eq!(function.cpu.status, CostStatus::Unknown);
        assert!(function.recursion_cycle);
    }
}

#[test]
fn temp_allocation_in_loop_separates_cumulative_from_live_peak() {
    let report = analyze("12_temp_alloc_in_loop");
    let function = report.function_by_name("temp_allocs").expect("temp_allocs");
    assert_eq!(function.cpu.class_label(), "O(N)");
    assert_eq!(function.cumulative_alloc_bytes.class_label(), "O(N)");
    assert_eq!(function.cumulative_alloc_bytes.status, CostStatus::Bounded);
    assert_eq!(function.peak_extra_bytes.class_label(), "O(1)");
    assert_eq!(
        function.peak_extra_bytes.upper,
        Some(SymbolicCost::Constant(32))
    );
    let alloc_site = function
        .sites
        .iter()
        .find(|site| site.opcode == "py.literal.tuple")
        .expect("tuple allocation site");
    assert_eq!(
        alloc_site.intrinsic.peak_extra_bytes,
        SymbolicCost::Constant(32)
    );
    assert_eq!(
        alloc_site.amplified.peak_extra_bytes,
        SymbolicCost::Constant(32)
    );
    assert_eq!(
        alloc_site.amplified.cumulative_alloc_bytes.class_label(),
        "O(N)"
    );
    assert!(alloc_site.loop_path.len() == 1);
    assert!(!alloc_site.factors.is_empty());
}

#[test]
fn retained_accumulation_grows_peak_and_cumulative_quadratically() {
    let report = analyze("13_retained_accumulation");
    let function = report.function_by_name("pairs").expect("pairs");
    assert_eq!(function.cumulative_alloc_bytes.class_label(), "O(N^2)");
    assert_eq!(function.peak_extra_bytes.class_label(), "O(N^2)");
    let output = function
        .output_bytes
        .as_ref()
        .expect("returned list output");
    assert_eq!(output.class_label(), "O(N^2)");
    let append_site = function
        .sites
        .iter()
        .find(|site| site.catalog_target.as_deref() == Some("list.append"))
        .expect("append site");
    assert!(append_site.retained_peak);
    assert_eq!(
        append_site.amplified.peak_extra_bytes.class_label(),
        "O(N^2)"
    );
    let tuple_site = function
        .sites
        .iter()
        .find(|site| site.opcode == "py.literal.tuple")
        .expect("retained tuple site");
    assert!(tuple_site.retained_peak);
}

#[test]
fn comprehension_insertion_is_retained_output_memory() {
    let report = analyze("14_comprehension_materialize");
    let function = report.function_by_name("squares").expect("squares");
    assert_eq!(function.cpu.class_label(), "O(N)");
    assert_eq!(function.cumulative_alloc_bytes.class_label(), "O(N)");
    assert_eq!(function.peak_extra_bytes.class_label(), "O(N)");
    let insert = function
        .sites
        .iter()
        .find(|site| site.opcode == "py.comprehension.insert")
        .expect("insert site");
    assert!(insert.retained_peak);
}

#[test]
fn transitive_helper_call_gets_amplified_with_trace() {
    let report = analyze("08_helper_called_in_loop");
    let caller = report.function_by_name("caller").expect("caller");
    assert_eq!(caller.cpu.class_label(), "O(N*M)");
    assert_eq!(caller.cpu.status, CostStatus::Bounded);
    let trace = report
        .call_paths
        .iter()
        .find(|trace| trace.caller == caller.function && trace.function_path.len() == 2)
        .expect("call path trace");
    assert_eq!(trace.function_path, vec![caller.function, 1]);
    assert_eq!(trace.amplified_cpu.class_label(), "O(N*M)");
    assert!(!trace.loop_factors.is_empty());
    assert!(trace.description.contains("amplified"));
    let call_site = caller
        .sites
        .iter()
        .find(|site| site.inst == trace.caller_site)
        .expect("call site");
    assert_eq!(call_site.amplified.cpu.class_label(), "O(N*M)");
    assert_ne!(call_site.intrinsic.cpu, call_site.amplified.cpu);
}

#[test]
fn three_level_transitive_amplification_carries_complete_path() {
    let report = analyze("09_transitive_three_levels");
    let top = report.function_by_name("top").expect("top");
    assert_eq!(top.cpu.class_label(), "O(N*M*K)");
    let trace = report
        .call_paths
        .iter()
        .find(|trace| trace.function_path == vec![top.function, 2, 1])
        .expect("transitive trace top -> middle -> inner");
    assert!(!trace.steps.is_empty());
    let hotspot = report
        .hotspots
        .iter()
        .find(|hotspot| {
            hotspot.function == top.function && hotspot.kind == AntiPattern::NestedLinearMembership
        })
        .expect("propagated membership hotspot");
    let call_steps = hotspot
        .amplification_path
        .iter()
        .filter(|step| step.kind == AmplificationStepKind::Call)
        .count();
    let loop_steps = hotspot
        .amplification_path
        .iter()
        .filter(|step| step.kind == AmplificationStepKind::Loop)
        .count();
    assert_eq!(call_steps, 2);
    assert_eq!(loop_steps, 2);
    assert_eq!(hotspot.before_class, "O(N*M*K)");
    assert_ne!(hotspot.after_class, hotspot.before_class);
    assert_eq!(hotspot.intrinsic_span.file, 0);
}

#[test]
fn determinism_across_repeated_analysis() {
    for name in [
        "08_helper_called_in_loop",
        "13_retained_accumulation",
        "42_transitive_membership",
        "39_mixed_known_and_opaque",
    ] {
        let (source, module) = load(name);
        let first = analyze_module_with_source(&module, &source);
        let second = analyze_module_with_source(&module, &source);
        assert_eq!(first, second, "{name}: reports must be deterministic");
        assert_eq!(
            first.deterministic_fingerprint(),
            second.deterministic_fingerprint()
        );
    }
}

#[test]
fn reducible_and_irreducible_loop_classification() {
    let span = Span {
        file: 0,
        start: 0,
        end: 10,
    };
    let inst = |id: InstId| Instruction {
        id,
        opcode: "py.inplace.+=".into(),
        args: vec![],
        results: vec![],
        phi_inputs: vec![],
        effects: EffectMask::NONE,
        mutations: vec![],
        raises: Knowledge::Exact(TypeSet::closed(Vec::<String>::new())),
        allocation: None,
        span: span.clone(),
    };
    let function = FunctionIr {
        id: 7,
        span: span.clone(),
        entry: 0,
        params: vec![],
        values: vec![],
        blocks: vec![
            Block {
                id: 0,
                insts: vec![],
            },
            Block {
                id: 1,
                insts: vec![inst(1)],
            },
            Block {
                id: 2,
                insts: vec![inst(2)],
            },
        ],
        cfg: vec![
            CfgEdge {
                id: 0,
                from: 0,
                to: Some(1),
                kind: FlowKind::Normal,
                guard: None,
            },
            CfgEdge {
                id: 1,
                from: 0,
                to: Some(2),
                kind: FlowKind::Normal,
                guard: None,
            },
            CfgEdge {
                id: 2,
                from: 1,
                to: Some(2),
                kind: FlowKind::Normal,
                guard: None,
            },
            CfgEdge {
                id: 3,
                from: 2,
                to: Some(1),
                kind: FlowKind::Normal,
                guard: None,
            },
            CfgEdge {
                id: 4,
                from: 2,
                to: None,
                kind: FlowKind::Return,
                guard: None,
            },
        ],
        dfg: vec![],
        pdg: vec![],
        expressions: vec![],
        constraints: vec![],
        aliases: vec![],
        assumptions: vec![],
        unknowns: vec![],
        calls: vec![],
        external_deps: vec![],
    };
    let tree = build_loop_tree(&function);
    assert!(tree.regions.iter().any(|region| {
        region.kind == LoopKind::Irreducible && !region.reducible && region.bound.is_unknown()
    }));
    assert!(!tree.irreducible.is_empty());
    let module = ModuleIr {
        schema_version: SCHEMA_VERSION,
        language: Language::Python,
        files: vec![SourceFile {
            id: 0,
            path: "irreducible.py".into(),
            digest: "0".repeat(64),
        }],
        functions: vec![function],
    };
    let report = analyze_module(&module);
    let summary = report.function(7).expect("function 7");
    assert_eq!(summary.cpu.status, CostStatus::Unknown);
    assert!(summary
        .cpu
        .unknown_reasons()
        .iter()
        .any(|reason| reason.contains("irreducible")));
}

#[test]
fn recursive_bodies_expose_sites_and_recurrences_but_stay_unknown() {
    let report = analyze("10_recursive_linear");
    let function = report.function_by_name("rec").expect("rec");
    assert_eq!(function.cpu.status, CostStatus::Unknown);
    assert_eq!(function.peak_extra_bytes.status, CostStatus::Unknown);
    assert!(report.hotspots_for_function(function.function).is_empty());
    let calls: Vec<_> = function
        .sites
        .iter()
        .filter(|site| site.recurrence.is_some())
        .collect();
    assert_eq!(calls.len(), 1, "one self-call: {:?}", function.sites);
    assert!(calls[0].amplified.cpu.is_unknown());
    let recurrence = calls[0].recurrence.as_ref().unwrap();
    assert_eq!(
        recurrence,
        &Recurrence {
            branches: 1,
            shrink: Some(Shrink::Subtract(1)),
        }
    );
    assert_eq!(recurrence.calls_at(100.0), Some(100.0));

    let report = analyze("11_mutual_recursion");
    for name in ["even", "odd"] {
        let function = report.function_by_name(name).expect(name);
        assert_eq!(function.cpu.status, CostStatus::Unknown);
        let site = function
            .sites
            .iter()
            .find(|site| site.recurrence.is_some())
            .expect("call into the cycle");
        assert_eq!(
            site.recurrence.as_ref().unwrap().shrink,
            Some(Shrink::Subtract(1))
        );
    }
}

#[test]
fn recurrence_shapes_and_unbounded_recursion() {
    let source = "def fib(n):\n    if n <= 1:\n        return 1\n    return fib(n - 1) + fib(n - 2)\n\ndef halve(n):\n    if n <= 1:\n        return 0\n    return halve(n // 2) + 1\n\ndef loop(n):\n    if n:\n        return loop(n)\n    return 0\n\ndef caller(n):\n    return fib(n)\n";
    let module = lower_python("rec.py", source);
    let report = analyze_module_with_source(&module, source);
    let shape = |name: &str| {
        report
            .function_by_name(name)
            .expect(name)
            .sites
            .iter()
            .find_map(|site| site.recurrence.clone())
            .expect(name)
    };
    let fib = shape("fib");
    assert_eq!(fib.branches, 2);
    assert_eq!(fib.shrink, Some(Shrink::Subtract(1)));
    assert_eq!(fib.calls_at(100.0), Some(2f64.powi(30)));
    assert_eq!(fib.depth_at(100.0), Some(100.0));
    let halve = shape("halve");
    assert_eq!(halve.shrink, Some(Shrink::Divide(2)));
    assert!((halve.calls_at(100.0).unwrap() - 100f64.log2()).abs() < 1e-9);
    // No decreasing measure: the recursion is unbounded, nothing is claimed.
    let unbounded = shape("loop");
    assert_eq!(unbounded.shrink, None);
    assert_eq!(unbounded.calls_at(100.0), None);
    // A plain caller of a recursive function sees the callee's tree.
    assert_eq!(shape("caller"), fib);
    assert_eq!(
        report.function_by_name("caller").unwrap().cpu.status,
        CostStatus::Unknown
    );
}

#[test]
fn copy_and_alias_flags() {
    let report = analyze("25_slice_copy_in_loop");
    let function = report.function_by_name("slice_all").expect("slice_all");
    let slice = function
        .sites
        .iter()
        .find(|site| site.opcode == "py.subscript")
        .expect("slice site");
    assert!(slice.copies);
    assert!(function
        .sites
        .iter()
        .filter(|site| site.opcode.starts_with("py.iter"))
        .all(|site| !site.copies));

    let source = "def f(items):\n    other = items\n    other.append(1)\n    return len(items)\n\ndef g(items):\n    local = list(items)\n    return len(local)\n";
    let module = lower_python("alias.py", source);
    let report = analyze_module_with_source(&module, source);
    let aliased = |name: &str| {
        report
            .function_by_name(name)
            .unwrap()
            .sites
            .iter()
            .any(|site| site.may_alias)
    };
    assert!(aliased("f"), "two names share one list");
    assert!(!aliased("g"), "binding a fresh copy is not aliasing");
}
