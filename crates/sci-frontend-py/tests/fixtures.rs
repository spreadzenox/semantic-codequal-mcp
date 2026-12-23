use sci_frontend_py::{lower_python, PythonFrontend};
use sci_ir::*;
use std::collections::BTreeSet;

fn verify_fixture(name: &str, source: &str) {
    let path = format!("fixtures/m1_1/{name}.py");
    let module = lower_python(&path, source);
    if let Err(errors) = validate(&module) {
        panic!("{name}: {errors:#?}");
    }
    let canonical = module.to_canonical_json().unwrap();
    assert_eq!(
        canonical,
        lower_python(&path, source).to_canonical_json().unwrap()
    );
    assert_eq!(
        module.files[0].digest,
        blake3::hash(source.as_bytes()).to_hex().as_str()
    );
    assert_eq!(
        ResolutionMetrics::for_module(&module).source_bytes,
        source.len() as u64
    );
    let known_good = !matches!(
        name,
        "35_invalid_error" | "36_invalid_missing" | "37_partial"
    );
    assert_eq!(
        known_good,
        ResolutionMetrics::for_module(&module).partial_parse_regions == 0
    );
    for function in &module.functions {
        let metrics = ResolutionMetrics::for_function(function);
        assert_eq!(metrics.dispatch.evaluated, function.calls.len() as u64);
        assert_eq!(metrics.types.evaluated, function.values.len() as u64);
    }
}

macro_rules! fixtures {
    ($($test:ident: $name:literal),+ $(,)?) => {$(
        #[test]
        fn $test() {
            verify_fixture($name, include_str!(concat!("../../../fixtures/m1_1/", $name, ".py")));
        }
    )+};
}

fixtures! {
    fixture_01_locals: "01_locals",
    fixture_02_module_calls: "02_module_calls",
    fixture_03_closure: "03_closure",
    fixture_04_global: "04_global",
    fixture_05_nonlocal: "05_nonlocal",
    fixture_06_class_methods: "06_class_methods",
    fixture_07_parameters: "07_parameters",
    fixture_08_branch_phi: "08_branch_phi",
    fixture_09_elif: "09_elif",
    fixture_10_for_range: "10_for_range",
    fixture_11_nested_for: "11_nested_for",
    fixture_12_while: "12_while",
    fixture_13_loop_transfers: "13_loop_transfers",
    fixture_14_list_comprehension: "14_list_comprehension",
    fixture_15_nested_comprehension: "15_nested_comprehension",
    fixture_16_dict_comprehension: "16_dict_comprehension",
    fixture_17_set_comprehension: "17_set_comprehension",
    fixture_18_try_except: "18_try_except",
    fixture_19_try_finally: "19_try_finally",
    fixture_20_raise: "20_raise",
    fixture_21_with: "21_with",
    fixture_22_nested_with: "22_nested_with",
    fixture_23_yield: "23_yield",
    fixture_24_yield_from: "24_yield_from",
    fixture_25_async: "25_async",
    fixture_26_alias_slice: "26_alias_slice",
    fixture_27_alias_attribute: "27_alias_attribute",
    fixture_28_allocations: "28_allocations",
    fixture_29_imports: "29_imports",
    fixture_30_eval_twice: "30_eval_twice",
    fixture_31_getattr: "31_getattr",
    fixture_32_import_dynamic: "32_import_dynamic",
    fixture_33_dynamic_calls: "33_dynamic_calls",
    fixture_34_opaque_decorator: "34_opaque_decorator",
    fixture_35_invalid_error: "35_invalid_error",
    fixture_36_invalid_missing: "36_invalid_missing",
    fixture_37_partial: "37_partial",
    fixture_38_short_circuit: "38_short_circuit",
    fixture_39_generator_expression: "39_generator_expression",
    fixture_40_finally_with_loop: "40_finally_with_loop",
    fixture_41_async_for: "41_async_for",
    fixture_42_shadow_builtin: "42_shadow_builtin",
    fixture_43_lambdas: "43_lambdas",
    fixture_44_unicode: "44_unicode",
}

fn instructions(module: &ModuleIr) -> impl Iterator<Item = &Instruction> {
    module
        .functions
        .iter()
        .flat_map(|function| function.blocks.iter().flat_map(|block| &block.insts))
}

#[test]
fn lexical_calls_and_parameter_kinds() {
    let source = include_str!("../../../fixtures/m1_1/02_module_calls.py");
    let module = lower_python("calls.py", source);
    assert!(
        matches!(&module.functions[0].calls[0].targets, Knowledge::Exact(targets) if targets[0].function == Some(1))
    );
    assert!(
        matches!(&module.functions[2].calls[0].targets, Knowledge::Conditional(targets, valid) if targets[0].function == Some(1) && valid.len() == 1)
    );

    let source = include_str!("../../../fixtures/m1_1/07_parameters.py");
    let module = lower_python("params.py", source);
    let function = &module.functions[1];
    let kinds: Vec<_> = function
        .params
        .iter()
        .map(|&id| {
            let param = &function.values[id as usize];
            let expr = &function.expressions[*param.expr.value().unwrap() as usize];
            (expr.op.as_str(), expr.literal.as_deref().unwrap())
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("py.param.positional_only", "a"),
            ("py.param.positional", "b"),
            ("py.param.varargs", "args"),
            ("py.param.keyword_only", "named"),
            ("py.param.kwargs", "kwargs"),
        ]
    );
    assert_eq!(
        function.values[function.params[0] as usize].declared_types,
        Some(TypeSet::closed(["int"]))
    );
    assert!(instructions(&module).any(|inst| inst.opcode == "py.default.keyword_only"));
}

#[test]
fn two_opaque_branches_retain_operand_identity_at_phi() {
    let source = include_str!("../../../fixtures/m1_1/33_dynamic_calls.py");
    let module = lower_python("opaque.py", source);
    let function = &module.functions[1];
    let ids: BTreeSet<_> = function
        .calls
        .iter()
        .map(|call| call.targets.origin().unwrap().id.as_str())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())));
    assert!(function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .any(|inst| {
            let sources: BTreeSet<_> = inst
                .phi_inputs
                .iter()
                .filter_map(|input| {
                    function.values[input.value as usize]
                        .types
                        .origin()
                        .map(|origin| origin.id.as_str())
                })
                .collect();
            sources == ids
        }));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::True && edge.guard.is_some()));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::False && edge.guard.is_some()));
}

#[test]
fn builtin_opacity_and_shadowing() {
    let samples = [
        (
            include_str!("../../../fixtures/m1_1/30_eval_twice.py"),
            OriginKind::Eval,
        ),
        (
            include_str!("../../../fixtures/m1_1/31_getattr.py"),
            OriginKind::DynamicAttribute,
        ),
        (
            include_str!("../../../fixtures/m1_1/32_import_dynamic.py"),
            OriginKind::ExternalModule,
        ),
        (
            include_str!("../../../fixtures/m1_1/42_shadow_builtin.py"),
            OriginKind::DynamicCall,
        ),
    ];
    for (source, expected) in samples {
        let module = lower_python("opaque.py", source);
        let mut ids = BTreeSet::new();
        for call in &module.functions[1].calls {
            let origin = call.targets.origin().unwrap();
            assert_eq!(origin.kind, expected);
            assert!(!origin.reason.is_empty());
            assert!(origin.span.start < origin.span.end);
            assert_eq!(origin.effects.may, EffectMask::ALL);
            assert!(ids.insert(&origin.id));
            if expected == OriginKind::ExternalModule {
                assert_eq!(origin.dependencies.len(), 1);
            }
        }
        assert!(!ids.is_empty());
    }
}

#[test]
fn loop_backedges_and_local_mutations() {
    let module = lower_python(
        "loops.py",
        include_str!("../../../fixtures/m1_1/10_for_range.py"),
    );
    let function = &module.functions[1];
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.to.is_some_and(|target| target < edge.from)));
    assert!(function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .any(|inst| inst.opcode == "phi" && inst.phi_inputs.len() == 2));
    assert!(function
        .calls
        .iter()
        .any(|call| call.targets.value().is_some_and(|targets| targets
            .iter()
            .any(|target| target.symbol == "builtins.range"))));

    let module = lower_python(
        "alias.py",
        include_str!("../../../fixtures/m1_1/26_alias_slice.py"),
    );
    let function = &module.functions[1];
    assert!(function
        .aliases
        .iter()
        .any(|alias| alias.fact == Knowledge::Exact(AliasKind::Must)
            && function.params.contains(&alias.left)));
    let write = instructions(&module)
        .find(|inst| inst.opcode == "py.setitem")
        .unwrap();
    assert_eq!(write.mutations.len(), 1);
    let mutation = &write.mutations[0];
    assert_ne!(mutation.before, mutation.after);
    assert!(write.args.contains(&mutation.target) && write.results.contains(&mutation.after));
    assert!(instructions(&module).any(|inst| inst.opcode == "py.slice"));
}

#[test]
fn exceptions_cleanup_suspension_and_allocations() {
    let module = lower_python(
        "finally.py",
        include_str!("../../../fixtures/m1_1/19_try_finally.py"),
    );
    let function = &module.functions[1];
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Finally && edge.to.is_some()));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Exception && edge.to.is_some()));
    assert!(instructions(&module).any(|inst| inst.opcode == "py.return.pending"));
    assert!(instructions(&module).any(|inst| inst.opcode == "py.raise"));

    let module = lower_python(
        "async.py",
        include_str!("../../../fixtures/m1_1/25_async.py"),
    );
    let function = &module.functions[1];
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Resume && edge.to.is_some()));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Yield && edge.to.is_none()));
    for opcode in ["py.with.aenter", "py.with.aexit", "py.await"] {
        assert!(
            instructions(&module).any(|inst| inst.opcode == opcode),
            "{opcode}"
        );
    }

    let module = lower_python(
        "alloc.py",
        include_str!("../../../fixtures/m1_1/28_allocations.py"),
    );
    assert_eq!(
        instructions(&module)
            .filter(|inst| inst.allocation.is_some())
            .count(),
        8
    );
}

#[test]
fn recovery_and_incremental_unicode_edit() {
    let source = include_str!("../../../fixtures/m1_1/36_invalid_missing.py");
    let mut frontend = PythonFrontend::new();
    let mut snapshot = frontend.parse("edit.py", source);
    let initial = snapshot.lower();
    let origins: Vec<_> = initial
        .functions
        .iter()
        .flat_map(|function| &function.unknowns)
        .filter(|origin| origin.kind == OriginKind::PartialParse)
        .collect();
    assert!(origins
        .iter()
        .any(|origin| origin.reason.contains("MISSING") && origin.span.start == origin.span.end));
    assert!(origins
        .iter()
        .all(|origin| origin.span.end <= source.len() as u64));
    let metrics = ResolutionMetrics::for_module(&initial);
    assert!(metrics.partial_parse_regions > 0 && metrics.syntax.unknown > 0);
    let new_source = "def identité(élément):\n    return élément\n";
    frontend.reparse(&mut snapshot, new_source);
    let edited = snapshot.lower();
    assert!(!snapshot.tree().root_node().has_error());
    assert_eq!(
        edited.to_canonical_json().unwrap(),
        lower_python("edit.py", new_source)
            .to_canonical_json()
            .unwrap()
    );
    let incremental = "def identité(éléphant):\n    return élément\n";
    frontend.reparse(&mut snapshot, incremental);
    assert_eq!(
        snapshot.lower().to_canonical_json().unwrap(),
        lower_python("edit.py", incremental)
            .to_canonical_json()
            .unwrap()
    );
    assert_eq!(
        ResolutionMetrics::for_module(&edited).partial_parse_regions,
        0
    );
}

#[test]
fn generator_body_and_comprehension_targets_have_distinct_scopes() {
    let source = "def outer(items):\n    marker = 17\n    a = (transform(marker) for marker in items)\n    b = [v for v in items]\n    return marker, a, b\n";
    let module = lower_python("generator.py", source);
    validate(&module).unwrap();
    let outer = &module.functions[1];
    let generator = &module.functions[2];
    assert_eq!(generator.params.len(), 1);
    assert!(outer.calls.is_empty());
    assert_eq!(generator.calls.len(), 1);
    assert!(generator
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Yield));
    assert!(outer.cfg.iter().all(|edge| edge.kind != FlowKind::Yield));
    assert!(outer
        .expressions
        .iter()
        .any(|expr| expr.op == "py.generator.body"));
}

#[test]
fn truncated_edits_still_validate() {
    let source = include_str!("../../../fixtures/m1_1/40_finally_with_loop.py");
    let mut frontend = PythonFrontend::new();
    let mut parsed = frontend.parse("truncated.py", source);
    for (end, _) in source.char_indices().rev().step_by(7) {
        frontend.reparse(&mut parsed, &source[..end]);
        let module = parsed.lower();
        if let Err(errors) = validate(&module) {
            panic!("byte {end}: {errors:#?}");
        }
        assert_eq!(
            module.to_canonical_json().unwrap(),
            lower_python("truncated.py", &source[..end])
                .to_canonical_json()
                .unwrap()
        );
    }
}
