use sci_cost::*;
use sci_frontend_py::lower_python;

fn check_fixture(name: &str, expect_opaque: bool) {
    let path = format!("fixtures/m1_4/{name}.py");
    let source = std::fs::read_to_string(format!("../../{path}"))
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    let module = lower_python(&path, &source);
    if let Err(errors) = sci_ir::validate(&module) {
        panic!("{name}: invalid IR: {errors:#?}");
    }
    let first = analyze_module_with_source(&module, &source);
    let second = analyze_module_with_source(&module, &source);
    assert_eq!(first, second, "{name}: analysis must be deterministic");
    assert_eq!(
        first.deterministic_fingerprint(),
        second.deterministic_fingerprint()
    );
    assert_eq!(first.catalog_version, COST_CATALOG_VERSION);
    assert!(
        first
            .functions
            .iter()
            .any(|function| function.function != 0),
        "{name}: expected at least one function"
    );
    if expect_opaque {
        assert!(
            !first.opaque_dependencies.is_empty(),
            "{name}: expected opaque dependency"
        );
    } else {
        assert!(
            first.opaque_dependencies.is_empty(),
            "{name}: unexpected opaque dependencies: {:?}",
            first.opaque_dependencies
        );
    }
    for function in &first.functions {
        assert_eq!(
            function.cpu.status == CostStatus::Bounded,
            function.cpu.unknown_reasons().is_empty(),
            "{name}: bounded status must correspond to no unknown reasons"
        );
    }
}

macro_rules! fixtures {
    ($($test:ident: $name:literal => $opaque:literal),+ $(,)?) => {
        $(
            #[test]
            fn $test() {
                check_fixture($name, $opaque);
            }
        )+
        #[test]
        fn fixture_count_is_at_least_25() {
            let count = 0 $(+ { let _ = stringify!($test); 1 })+;
            assert!(count >= 25, "expected at least 25 fixtures, got {count}");
        }
    };
}

fixtures! {
    fixture_01: "01_simple_sum" => false,
    fixture_02: "02_nested_rect" => false,
    fixture_03: "03_dependent_triangle" => false,
    fixture_04: "04_triple_dependent" => false,
    fixture_05: "05_while_unknown" => false,
    fixture_06: "06_range_constant" => false,
    fixture_07: "07_for_iterable" => false,
    fixture_08: "08_helper_called_in_loop" => false,
    fixture_09: "09_transitive_three_levels" => false,
    fixture_10: "10_recursive_linear" => false,
    fixture_11: "11_mutual_recursion" => false,
    fixture_12: "12_temp_alloc_in_loop" => false,
    fixture_13: "13_retained_accumulation" => false,
    fixture_14: "14_comprehension_materialize" => false,
    fixture_15: "15_membership_list" => false,
    fixture_16: "16_membership_tuple" => false,
    fixture_17: "17_membership_set_optimal" => false,
    fixture_18: "18_membership_dict_optimal" => false,
    fixture_19: "19_regex_compile_in_loop" => false,
    fixture_20: "20_regex_compile_outside_optimal" => false,
    fixture_21: "21_string_concat_in_loop" => false,
    fixture_22: "22_string_join_optimal" => false,
    fixture_23: "23_json_roundtrip" => false,
    fixture_24: "24_list_copy_in_loop" => false,
    fixture_25: "25_slice_copy_in_loop" => false,
    fixture_26: "26_sorted_optimal" => false,
    fixture_27: "27_numpy_matmul_optimal" => false,
    fixture_28: "28_numpy_at_optimal" => false,
    fixture_29: "29_numpy_sum_optimal" => false,
    fixture_30: "30_pandas_iterrows_loop" => false,
    fixture_31: "31_pandas_apply_loop" => false,
    fixture_32: "32_pandas_concat_loop" => false,
    fixture_33: "33_pandas_copy_loop" => false,
    fixture_34: "34_polars_collect_loop" => false,
    fixture_35: "35_polars_lazy_collect_optimal" => false,
    fixture_36: "36_opaque_eval" => true,
    fixture_37: "37_dynamic_call" => true,
    fixture_38: "38_opaque_method_call" => true,
    fixture_39: "39_mixed_known_and_opaque" => true,
    fixture_40: "40_regex_varying_pattern" => false,
    fixture_41: "41_set_local_build" => false,
    fixture_42: "42_transitive_membership" => false,
    fixture_43: "43_string_concat_plus_assign" => false,
    fixture_44: "44_string_concat_fstring" => false,
    fixture_45: "45_string_concat_initial_literal" => false,
    fixture_46: "46_string_concat_bytes" => false,
    fixture_47: "47_string_concat_str_call" => false,
    fixture_48: "48_numeric_accumulator_optimal" => false,
    fixture_49: "49_string_concat_outside_loop_optimal" => false,
    fixture_50: "50_string_builder_temp_optimal" => false,
}

#[test]
fn fixture_directory_contains_expected_number_of_python_files() {
    let entries = std::fs::read_dir("../../fixtures/m1_4").expect("fixtures dir");
    let count = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("py"))
        .count();
    assert!(count >= 25, "expected >=25 Python fixtures, found {count}");
}
