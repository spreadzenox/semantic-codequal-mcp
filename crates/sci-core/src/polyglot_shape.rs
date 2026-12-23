//! Portable function-body features. Only syntax kinds, argument counts and
//! small integer values participate. Names and string contents are opaque.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub(crate) struct Shape {
    arity: usize,
    inline: bool,
    closures: Vec<usize>,
    events: Vec<u8>,
    condensed: Option<Box<Shape>>,
    control: Vec<(u8, u16)>,
    counts: [u32; 32],
    calls: Vec<usize>,
    integers: Vec<u8>,
}

pub(crate) fn shapes(tree: &sci_frontend_ts::Tree, source: &str) -> BTreeMap<usize, Shape> {
    // Bracket macros have an opaque token tree. Try parsing the payloads
    // as array expressions, preserving byte offsets and falling back to
    // the original CST if that interpretation is ill-formed.
    let arrays;
    let tree = if tree.root_node().kind() == "source_file" && source.contains("![") {
        let mut bytes = source.as_bytes().to_owned();
        for (i, _) in source.match_indices("![") {
            let mut j = i;
            while j > 0 && (bytes[j - 1].is_ascii_alphanumeric() || bytes[j - 1] == b'_') {
                j -= 1;
            }
            if j < i {
                bytes[j..=i].fill(b' ');
            }
        }
        let text = std::str::from_utf8(&bytes).expect("only ASCII replaced");
        arrays = sci_frontend_rs::RustFrontend::new()
            .parse("body.rs", text)
            .tree()
            .clone();
        if arrays.root_node().has_error() {
            tree
        } else {
            &arrays
        }
    } else {
        tree
    };
    let mut result = BTreeMap::new();
    let mut nodes = vec![tree.root_node()];
    while let Some(node) = nodes.pop() {
        nodes.extend(node.named_children(&mut node.walk()));
        if !matches!(
            node.kind(),
            "function_definition"
                | "function_item"
                | "function_declaration"
                | "method_declaration"
                | "method_definition"
                | "function_expression"
                | "arrow_function"
                | "generator_function_declaration"
                | "generator_function"
                | "func_literal"
                | "closure_expression"
        ) {
            continue;
        }
        let Some(body) = node.child_by_field_name("body") else {
            continue;
        };
        let mut shape = Shape::default();
        if let Some(params) = node.child_by_field_name("parameters") {
            for p in params.named_children(&mut params.walk()) {
                match p.kind() {
                    "self_parameter" | "keyword_separator" | "positional_separator" | "comment" => {
                    }
                    "identifier"
                        if matches!(&source[p.byte_range()], "self" | "cls")
                            && node.kind() == "function_definition"
                            && shape.arity == 0 => {}
                    "parameter_declaration" => {
                        shape.arity += p
                            .children_by_field_name("name", &mut p.walk())
                            .count()
                            .max(1)
                    }
                    _ => shape.arity += 1,
                }
            }
        } else if node.child_by_field_name("parameter").is_some() {
            shape.arity = 1;
        }
        shape.inline = matches!(node.kind(), "func_literal" | "closure_expression")
            || matches!(node.kind(), "function_expression" | "arrow_function")
                && node.parent().is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "arguments" | "argument_list" | "return_statement" | "array"
                    )
                });
        let project = |condense: bool| {
            let mut shape = shape.clone();
            let mut stack = vec![(body, 0u16)];
            while let Some((n, mut depth)) = stack.pop() {
                let k = n.kind();
                // Treat an unbraced guard as a predicate application in
                // the compact view. A port can replace it with an assertion.
                if condense
                    && k == "if_statement"
                    && n.child_by_field_name("consequence")
                        .is_some_and(|c| c.kind() != "statement_block" && c.kind() != "block")
                {
                    shape.calls.push(1);
                    shape.counts[10] += 1;
                    shape.events.push(10);
                    if let Some(c) = n.child_by_field_name("condition") {
                        stack.push((c, depth));
                    }
                    continue;
                }
                if condense
                    && k == "for_in_statement"
                    && n.child_by_field_name("body")
                        .is_some_and(|c| c.kind() != "statement_block")
                {
                    shape.calls.push(1);
                    shape.counts[10] += 1;
                    shape.events.push(10);
                    continue;
                }
                if condense
                    && k == "binary_expression"
                    && n.child_by_field_name("operator")
                        .is_some_and(|op| matches!(op.kind(), "&&" | "||" | "??"))
                {
                    if let Some(left) = n.child_by_field_name("left") {
                        stack.push((left, depth));
                    }
                    continue;
                }
                if matches!(
                    k,
                    "function_definition"
                        | "function_expression"
                        | "arrow_function"
                        | "func_literal"
                        | "closure_expression"
                        | "lambda"
                ) {
                    shape.closures.push(
                        n.child_by_field_name("parameters")
                            .map_or(1, |p| p.named_child_count()),
                    );
                }
                // Projections through positional fields can be opaque
                // values in the target language.
                if condense
                    && matches!(
                        k,
                        "call_expression" | "field_expression" | "index_expression"
                    )
                {
                    let mut base = n;
                    let mut positional = false;
                    while matches!(
                        base.kind(),
                        "call_expression" | "field_expression" | "index_expression"
                    ) {
                        if base
                            .child_by_field_name("field")
                            .is_some_and(|f| f.kind() == "integer_literal")
                        {
                            positional = true;
                            break;
                        }
                        let Some(next) = base.named_child(0) else {
                            break;
                        };
                        base = next;
                    }
                    if positional {
                        continue;
                    }
                }
                let index = match k {
                    "assignment_statement"
                        if n.child_by_field_name("left")
                            .is_some_and(|a| &source[a.byte_range()] == "_") =>
                    {
                        32
                    }
                    "scoped_identifier"
                        if n.parent().is_some_and(|p| p.kind() == "call_expression") =>
                    {
                        11
                    }
                    "typeof" | "~" | "^" => 26,
                    "pair"
                        if n.child_by_field_name("key")
                            .is_some_and(|key| key.kind() == "property_identifier") =>
                    {
                        shape.counts[14] += 1;
                        shape.events.push(14);
                        32
                    }
                    "macro_invocation" => {
                        shape.calls.push(1);
                        shape.events.push(10);
                        shape.counts[10] += 1;
                        continue;
                    }

                    "if_statement" | "elif_clause" | "if_expression" => 0,
                    "while_statement" | "for_statement" | "for_in_statement" | "for_expression"
                    | "while_expression" | "loop_expression" | "do_statement" | "for_in_clause" => {
                        1
                    }
                    "return_statement" | "return_expression" => 2,
                    "switch_statement"
                    | "match_statement"
                    | "match_expression"
                    | "expression_switch_statement"
                    | "type_switch_statement" => 3,
                    "try_statement" | "try_block" => 4,
                    "throw_statement" | "raise_statement" => 5,
                    "break_statement" | "break_expression" => 6,
                    "continue_statement" | "continue_expression" => 7,
                    "case_clause" | "match_arm" | "switch_case" | "expression_case" => 8,
                    "conditional_expression" | "ternary_expression" => 9,
                    "jsx_element" | "jsx_self_closing_element" => {
                        let opening = if k == "jsx_element" {
                            n.named_child(0).unwrap_or(n)
                        } else {
                            n
                        };
                        let attributes = opening
                            .named_children(&mut opening.walk())
                            .filter(|a| matches!(a.kind(), "jsx_attribute" | "jsx_expression"))
                            .count();
                        let children = if k == "jsx_element" {
                            n.named_child_count().saturating_sub(2)
                        } else {
                            0
                        };
                        shape.calls.push(attributes + children);
                        10
                    }
                    "jsx_text" => {
                        shape.counts[14] += 1;
                        continue;
                    }
                    "jsx_closing_element" => continue,
                    "<" | ">" | "/" if n.parent().is_some_and(|p| p.kind().starts_with("jsx_")) => {
                        continue
                    }
                    "await_expression" | "await" if n.is_named() => {
                        shape.calls.push(1);
                        10
                    }
                    "call" | "call_expression" | "new_expression" => {
                        let args = n.child_by_field_name("arguments");
                        shape.calls.push(args.map_or(0, |args| {
                            args.named_children(&mut args.walk())
                                .filter(|a| a.kind() != "comment")
                                .count()
                        }));
                        10
                    }
                    "attribute"
                    | "member_expression"
                    | "selector_expression"
                    | "field_expression" => 11,
                    "subscript" | "subscript_expression" | "index_expression" => 12,
                    "assignment"
                    | "assignment_expression"
                    | "short_var_declaration"
                    | "let_declaration"
                    | "variable_declarator"
                    | "assignment_statement"
                    | "augmented_assignment"
                    | "augmented_assignment_expression"
                    | "compound_assignment_expr" => 13,
                    "string"
                    | "concatenated_string"
                    | "string_literal"
                    | "raw_string_literal"
                    | "interpreted_string_literal"
                    | "regex"
                    | "template_string"
                    | "char_literal" => {
                        shape.events.push(14);
                        shape.counts[14] += 1;
                        continue;
                    }
                    "integer" | "integer_literal" | "int_literal" | "number" | "float"
                    | "float_literal" => {
                        if let Ok(value) = source[n.byte_range()].parse::<u8>() {
                            shape.integers.push(value);
                        }
                        15
                    }
                    "true" | "false" => 16,
                    "none" | "null" | "nil" => 17,
                    "==" | "===" | "is" => 18,
                    "!=" | "!==" | "is not" => 19,
                    "<" => 20,
                    ">" => 21,
                    "<=" => 22,
                    ">=" => 23,
                    "and" | "&&" => 24,
                    "or" | "||" => 25,
                    "not" | "!" => 26,
                    "+" | "+=" => 27,
                    "-" | "-=" => 28,
                    "*" | "*=" => 29,
                    "/" | "//" | "/=" => 30,
                    "%" | "%=" => 31,
                    "comment"
                    | "line_comment"
                    | "block_comment"
                    | "type"
                    | "type_annotation"
                    | "type_arguments"
                    | "import_statement"
                    | "import_from_statement"
                    | "parameters"
                    | "formal_parameters" => continue,
                    _ => 32,
                };
                if index < 32 {
                    shape.events.push(index as u8);
                    shape.counts[index] += 1;
                }
                if index < 10 {
                    shape.control.push((index as u8, depth));
                    depth = depth.saturating_add(1);
                }
                // An unfinished port may retain only the lead expression of
                // each multiline call chain. Index a second, coarser view in
                // which adjacent statements after a call are continuations.
                if condense && matches!(k, "statement_block" | "statement_list" | "block") {
                    let mut pending = Vec::new();
                    let mut continuation = false;
                    for child in n.named_children(&mut n.walk()) {
                        if matches!(child.kind(), "comment" | "line_comment" | "block_comment") {
                            continue;
                        }
                        if !continuation {
                            pending.push((child, depth));
                        }
                        continuation = source[child.byte_range()].trim_end().ends_with([')', ']']);
                    }
                    stack.extend(pending.into_iter().rev());
                    continue;
                }
                for i in (0..n.child_count()).rev() {
                    if let Some(child) = n.child(i) {
                        stack.push((child, depth));
                    }
                }
            }
            shape.integers.sort_unstable();
            shape
        };
        let mut full = project(false);
        if node.kind() != "function_definition" {
            let compressed = project(true);
            if compressed != full {
                full.condensed = Some(Box::new(compressed));
            }
        }
        result.insert(node.start_byte(), full);
    }
    result
}

impl Shape {
    pub fn bucket(&self) -> (u16, u16) {
        (
            self.counts[1].min(3) as u16,
            (self.counts[0].min(16) + 1).ilog2() as u16,
        )
    }
    pub fn score(&self, other: &Self) -> f64 {
        let mut d = self.distance(other);
        if let Some(short) = &other.condensed {
            d = d.min(self.distance(short) + 0.4);
        }
        if other.inline && !self.inline {
            d += 14.0;
        }
        1.0 / (1.0 + d / 12.0)
    }
    fn distance(&self, other: &Self) -> f64 {
        let mut d = 4.5 * self.arity.abs_diff(other.arity).min(4) as f64;
        for (i, (&a, &b)) in self.counts.iter().zip(&other.counts).enumerate() {
            let weight = match i {
                0 | 1 | 3 => 2.8,
                2 | 6 | 7 => 1.8,
                4 | 5 | 8 | 9 => 1.2,
                10 | 13 | 14 | 15 => 0.9,
                11 | 12 | 17 => 0.55,
                _ => 0.8,
            };
            d += weight * f64::from(a.abs_diff(b)) / (1.0 + 0.12 * f64::from(a.min(b)));
        }
        if self.closures != other.closures {
            d += 2.6 * self.closures.len().abs_diff(other.closures.len()).min(3) as f64 + 1.6;
        }
        if (self.counts[3] > 0) != (other.counts[3] > 0) {
            d += 12.0;
        }
        if self.control != other.control {
            d += 1.2;
            if self
                .control
                .iter()
                .map(|x| x.0)
                .ne(other.control.iter().map(|x| x.0))
            {
                d += 1.3;
            }
        }
        if self.integers != other.integers {
            d += 1.2;
        }
        if self.calls != other.calls {
            d += 1.4
                + 0.4
                    * self
                        .calls
                        .iter()
                        .zip(&other.calls)
                        .filter(|(a, b)| a != b)
                        .count()
                        .min(6) as f64;
        }
        if self.events.is_empty() {
            return d;
        }
        let prefix = self
            .events
            .iter()
            .zip(&other.events)
            .take_while(|(a, b)| a == b)
            .count();
        d += 6.0 * (1.0 - prefix.min(10) as f64 / self.events.len().clamp(1, 10) as f64);
        if prefix >= 3 && prefix == self.events.len() && other.events.len() > prefix {
            d = d.min(
                4.0 + 2.0 * self.arity.abs_diff(other.arity) as f64
                    + 0.3 * (other.events.len() - prefix) as f64,
            );
        }
        if self.events == other.events {
            d = d.min(d * 0.8);
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn python(source: &str) -> Shape {
        let parsed = sci_frontend_py::PythonFrontend::new().parse("input.py", source);
        shapes(parsed.tree(), source).remove(&0).unwrap()
    }

    #[test]
    fn structure_ignores_names_and_literal_text_but_preserves_order() {
        let a = python("def foo(x):\n    if x:\n        return bar('a', 2)\n    return x\n");
        let b =
            python("def zap(y):\n    if y:\n        return other('unrelated', 2)\n    return y\n");
        let c =
            python("def zap(y):\n    return y\n    if y:\n        return other('unrelated', 2)\n");
        assert_eq!(a, b);
        assert_eq!(a.calls, [2]);
        assert_eq!(a.integers, [2]);
        assert_eq!(a.control, [(0, 0), (2, 1), (2, 0)]);
        assert!(a.score(&b) > a.score(&c));
    }
    #[test]
    fn same_nested_control_and_calls_across_frontends() {
        let py = python("def f(x):\n    for i in x:\n        if i > 0:\n            return g(i)\n");
        let go="package sample\nfunc test(values []int) int { for _, n := range values { if n > 0 {return h(n)} } }";
        let parsed = sci_frontend_go::GoFrontend::new().parse("src.go", go);
        let shape = shapes(parsed.tree(), go).into_values().next().unwrap();
        assert_eq!(shape.arity, py.arity);
        assert_eq!(shape.control, py.control);
        assert_eq!(shape.calls, py.calls);
        assert_eq!(shape.integers, py.integers);
    }
}
