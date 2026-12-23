//! Optional deterministic scheduling only. No F2 features or solver verdicts.
use sci_frontend_py::PythonFrontend;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Route {
    Now,
    Later,
    SkipAdvisory,
}

#[derive(Default)]
struct Features {
    branches: usize,
    operators: usize,
    sequence: bool,
    opaque: bool,
}

impl Features {
    fn extract(&mut self, source: &str) -> Option<()> {
        if source.len() > 65536 {
            return None;
        }
        let parsed = PythonFrontend::new().parse("route.py", source);
        let root = parsed.tree().root_node();
        if root.has_error() {
            return None;
        }
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "if_statement" | "elif_clause" | "conditional_expression" | "boolean_operator" => {
                    self.branches += 1
                }
                "binary_operator" | "comparison_operator" | "unary_operator" => self.operators += 1,
                "for_statement"
                | "while_statement"
                | "list_comprehension"
                | "generator_expression"
                | "subscript" => self.sequence = true,
                "call" => match source.get(node.child_by_field_name("function")?.byte_range())? {
                    "any" | "all" | "sum" | "map" | "filter" | "len" | "list" => {
                        self.sequence = true
                    }
                    _ => self.opaque = true,
                },
                "await" | "yield" | "global_statement" | "nonlocal_statement" => self.opaque = true,
                _ => {}
            }
            stack.extend((0..node.named_child_count()).filter_map(|i| node.named_child(i)));
        }
        Some(())
    }
}

/// Explicit requests and gate candidates bypass the optional filter. A skip
/// represents Unknown. Invalid or out-of-budget input falls back to verification.
pub fn route(left: &str, right: &str, advisory: bool) -> Route {
    if !advisory {
        return Route::Now;
    }
    let mut f = Features::default();
    if f.extract(left).and_then(|_| f.extract(right)).is_none() {
        Route::Now
    } else if f.opaque && !f.sequence {
        Route::SkipAdvisory
    } else if f.sequence || f.branches > 8 || f.operators > 64 {
        Route::Later
    } else {
        Route::Now
    }
}

/// Run a verifier on the chosen queue. Only advisory callers may opt in;
/// disabling routing (for example after drift) goes straight to verification.
pub fn verify_with_route(
    left: &str,
    right: &str,
    advisory: bool,
    enabled: bool,
    verify: impl FnOnce(Route) -> sci_verify::VerifyOutcome,
) -> sci_verify::VerifyOutcome {
    match route(left, right, advisory && enabled) {
        Route::SkipAdvisory => sci_verify::VerifyOutcome::Unknown {
            timed_out: false,
            missing: vec!["Verification skipped during advisory exploration.".into()],
        },
        queue => verify(queue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bypass_and_fallback() {
        assert_eq!(route("f(x)", "g(x)", false), Route::Now);
        assert_eq!(route("f(x)", "g(", true), Route::Now);
        assert_eq!(route("f(x)", "g(x)", true), Route::SkipAdvisory);
        assert_eq!(route("sum(xs)", "1", true), Route::Later);
        let skipped = verify_with_route("f(x)", "g(x)", true, true, |_| unreachable!());
        assert!(matches!(skipped, sci_verify::VerifyOutcome::Unknown { .. }));
        for (advisory, enabled) in [(true, false), (false, true)] {
            let mut ran = false;
            verify_with_route("f(x)", "g(x)", advisory, enabled, |queue| {
                assert_eq!(queue, Route::Now);
                ran = true;
                sci_verify::VerifyOutcome::Unknown {
                    timed_out: false,
                    missing: vec![],
                }
            });
            assert!(ran);
        }
    }
}
