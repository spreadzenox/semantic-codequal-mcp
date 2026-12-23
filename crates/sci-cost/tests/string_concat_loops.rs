use sci_cost::*;
use sci_frontend_py::lower_python;

fn analyze_source(name: &str, source: &str) -> ModuleCostReport {
    let path = format!("fixtures/m1_4/{name}.py");
    let module = lower_python(&path, source);
    sci_ir::validate(&module).unwrap_or_else(|errors| panic!("{name}: {errors:?}"));
    analyze_module_with_source(&module, source)
}

fn fixture(name: &str) -> ModuleCostReport {
    let path = format!("../../fixtures/m1_4/{name}.py");
    let source = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    analyze_source(name, &source)
}

fn assert_hotspot(name: &str, function_name: &str) {
    let report = fixture(name);
    let function = report
        .function_by_name(function_name)
        .unwrap_or_else(|| panic!("{name}: missing {function_name}"));
    assert_eq!(function.cpu.class_label(), "O(N^2)", "{name}: cpu");
    assert_eq!(
        function.cumulative_alloc_bytes.class_label(),
        "O(N^2)",
        "{name}: alloc"
    );
    let hotspot = report
        .hotspots
        .iter()
        .find(|hotspot| hotspot.kind == AntiPattern::StringConcatInLoop)
        .unwrap_or_else(|| panic!("{name}: missing StringConcatInLoop hotspot"));
    assert_eq!(hotspot.before_class, "O(N^2)");
    assert_eq!(hotspot.after_class, "O(N)");
    assert!(hotspot.recommendation.contains("join"), "{name}");
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::PreserveOrder));
    assert!(hotspot
        .preconditions
        .iter()
        .any(|pre| pre.kind == PreconditionKind::NoSharedMutation));
}

fn assert_no_concat(name: &str, function_name: &str) {
    let report = fixture(name);
    assert!(
        report
            .hotspots
            .iter()
            .all(|hotspot| hotspot.kind != AntiPattern::StringConcatInLoop),
        "{name}: unexpected concat hotspot: {:?}",
        report.hotspots
    );
    let function = report
        .function_by_name(function_name)
        .unwrap_or_else(|| panic!("{name}: missing {function_name}"));
    assert_eq!(function.cpu.status, CostStatus::Bounded, "{name}");
}

#[test]
fn plus_assignment_accumulates_string_in_loop() {
    assert_hotspot("43_string_concat_plus_assign", "render");
}

#[test]
fn fstring_inplace_accumulation_is_detected() {
    assert_hotspot("44_string_concat_fstring", "labels");
}

#[test]
fn initial_literal_then_plus_assign_is_detected() {
    assert_hotspot("45_string_concat_initial_literal", "prefix_lines");
}

#[test]
fn bytes_accumulation_is_detected() {
    assert_hotspot("46_string_concat_bytes", "join_bytes");
}

#[test]
fn str_call_rhs_detects_string_accumulation() {
    assert_hotspot("47_string_concat_str_call", "format_numbers");
}

#[test]
fn numeric_accumulation_has_zero_false_positives() {
    assert_no_concat("48_numeric_accumulator_optimal", "sum_values");
}

#[test]
fn concatenation_outside_loop_has_zero_false_positives() {
    assert_no_concat("49_string_concat_outside_loop_optimal", "combine");
}

#[test]
fn join_builder_with_temporary_has_zero_false_positives() {
    assert_no_concat("50_string_builder_temp_optimal", "decorate");
}

#[test]
fn literal_rhs_accumulation_inside_loop_is_detected() {
    let source =
        "def build(n):\n    s = \"\"\n    for _ in range(n):\n        s += \"x\"\n    return s\n";
    let report = analyze_source("inline_literal_rhs", source);
    assert!(report
        .hotspots
        .iter()
        .any(|hotspot| hotspot.kind == AntiPattern::StringConcatInLoop));
}

#[test]
fn numeric_plus_plus_assignment_is_not_flagged() {
    let source = "def build(n):\n    total = 0\n    for i in range(n):\n        total += i\n        total = total + i\n    return total\n";
    let report = analyze_source("inline_numeric", source);
    assert!(report.hotspots.is_empty(), "{:?}", report.hotspots);
}

#[test]
fn non_accumulating_string_temporary_is_not_flagged() {
    let source = "def build(parts):\n    last = \"\"\n    for part in parts:\n        temp = last + part\n        last = part\n    return temp\n";
    let report = analyze_source("inline_temp", source);
    assert!(report
        .hotspots
        .iter()
        .all(|hotspot| hotspot.kind != AntiPattern::StringConcatInLoop));
}

fn concat_hotspots(name: &str, source: &str) -> usize {
    analyze_source(name, source)
        .hotspots
        .iter()
        .filter(|hotspot| hotspot.kind == AntiPattern::StringConcatInLoop)
        .count()
}

#[test]
fn a_string_started_again_at_each_iteration_is_not_flagged() {
    let source = "def lines(rows):\n    out = []\n    for row in rows:\n        line = f\"{row.name} ok\"\n        if row.late:\n            line += \" (late)\"\n        line += f\" | {row.ratio:5.2f}x\"\n        out.append(line)\n    return out\n";
    assert_eq!(concat_hotspots("inline_restart", source), 0);
}

#[test]
fn a_string_started_from_a_call_or_a_sum_at_each_iteration_is_not_flagged() {
    let source = "def lines(rows, prefix):\n    out = []\n    for row in rows:\n        line = prefix + row.name\n        line += \":\"\n        text = str(row.value)\n        text += \"\\n\"\n        out.append(line + text)\n    return out\n";
    assert_eq!(concat_hotspots("inline_restart_call", source), 0);
}

#[test]
fn a_string_restarted_outside_the_inner_loop_still_accumulates_in_it() {
    let source = "def lines(rows):\n    out = []\n    for row in rows:\n        line = \"\"\n        for cell in row:\n            line += str(cell)\n        out.append(line)\n    return out\n";
    assert_eq!(concat_hotspots("inline_inner", source), 1);
}

#[test]
fn a_string_rebuilt_from_itself_through_a_call_still_accumulates() {
    let source = "def text(parts):\n    out = \"\"\n    for part in parts:\n        out = out.strip()\n        out += str(part)\n    return out\n";
    assert_eq!(concat_hotspots("inline_through_call", source), 1);
}

#[test]
fn a_string_restarted_on_one_branch_only_still_accumulates() {
    let source = "def text(parts):\n    out = \"\"\n    for part in parts:\n        if part is None:\n            out = \"\"\n        out += str(part)\n    return out\n";
    assert_eq!(concat_hotspots("inline_branch", source), 1);
}

#[test]
fn an_attribute_extended_in_a_loop_is_still_flagged() {
    let source = "class Page:\n    def fill(self, parts):\n        self.text = \"\"\n        for part in parts:\n            self.text += str(part)\n";
    assert_eq!(concat_hotspots("inline_attribute", source), 1);
}

#[test]
fn a_string_that_only_shows_a_running_count_is_not_flagged() {
    let source = "def lines(rows):\n    out = []\n    count = 0\n    for row in rows:\n        count += 1\n        line = f\"{count}: \"\n        line += str(row)\n        out.append(line)\n    return out\n";
    assert_eq!(concat_hotspots("inline_count", source), 0);
}

#[test]
fn two_concatenations_on_the_same_accumulator_are_both_flagged() {
    let source = "def text(parts):\n    out = \"\"\n    for part in parts:\n        out += str(part)\n        out += \"\\n\"\n    return out\n";
    assert_eq!(concat_hotspots("inline_two", source), 2);
}

#[test]
fn a_bytearray_extended_in_a_loop_is_not_flagged() {
    // A bytearray grows in place; bytes are copied whole at each `+=`.
    let buffer = "def pack(rows):\n    raw = bytearray()\n    for row in rows:\n        raw.append(1)\n        raw += bytes(row)\n    return raw\n";
    assert_eq!(concat_hotspots("inline_bytearray", buffer), 0);
    let copied = "def pack(rows):\n    raw = b\"\"\n    for row in rows:\n        raw += bytes(row)\n    return raw\n";
    assert_eq!(concat_hotspots("inline_bytes", copied), 1);
}
