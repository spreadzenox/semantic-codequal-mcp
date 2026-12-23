//! Intrinsic and amplified site costs.

use crate::symbolic::{BoundExpr, OptimalityGap, SymbolicCost};
use sci_ir::{FnId, InstId, Span, SymbolId};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AmplificationKind {
    Loop,
    Call,
    Retained,
    Opaque,
}

/// One factor contributing to a site's amplified cost.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AmplificationFactor {
    pub kind: AmplificationKind,
    pub function: FnId,
    pub span: Span,
    pub description: String,
    pub bound: Option<BoundExpr>,
    pub factor: SymbolicCost,
}

impl AmplificationFactor {
    pub fn loop_factor(
        function: FnId,
        span: Span,
        bound: BoundExpr,
        factor: SymbolicCost,
        description: String,
    ) -> Self {
        Self {
            kind: AmplificationKind::Loop,
            function,
            span,
            description,
            bound: Some(bound),
            factor,
        }
    }

    pub fn call_factor(
        function: FnId,
        span: Span,
        description: String,
        factor: SymbolicCost,
    ) -> Self {
        Self {
            kind: AmplificationKind::Call,
            function,
            span,
            description,
            bound: None,
            factor,
        }
    }

    pub fn retained_factor(
        function: FnId,
        span: Span,
        description: String,
        factor: SymbolicCost,
    ) -> Self {
        Self {
            kind: AmplificationKind::Retained,
            function,
            span,
            description,
            bound: None,
            factor,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntrinsicCost {
    pub cpu: SymbolicCost,
    pub cumulative_alloc_bytes: SymbolicCost,
    pub peak_extra_bytes: SymbolicCost,
    pub input_bytes: Option<SymbolicCost>,
    pub output_bytes: Option<SymbolicCost>,
}

impl IntrinsicCost {
    pub fn new(
        cpu: SymbolicCost,
        cumulative_alloc_bytes: SymbolicCost,
        peak_extra_bytes: SymbolicCost,
    ) -> Self {
        Self {
            cpu,
            cumulative_alloc_bytes,
            peak_extra_bytes,
            input_bytes: None,
            output_bytes: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AmplifiedCost {
    pub cpu: SymbolicCost,
    pub cumulative_alloc_bytes: SymbolicCost,
    pub peak_extra_bytes: SymbolicCost,
    pub input_bytes: Option<SymbolicCost>,
    pub output_bytes: Option<SymbolicCost>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CallPathFrame {
    pub function: FnId,
    pub inst: InstId,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SiteCost {
    pub function: FnId,
    pub inst: InstId,
    pub opcode: String,
    pub span: Span,
    pub intrinsic: IntrinsicCost,
    pub amplified: AmplifiedCost,
    pub loop_path: Vec<usize>,
    pub loop_bounds: Vec<BoundExpr>,
    pub factors: Vec<AmplificationFactor>,
    pub call_path: Vec<CallPathFrame>,
    pub retained_peak: bool,
    pub opaque_symbol: Option<SymbolId>,
    pub catalog_target: Option<String>,
    pub optimality_gap: OptimalityGap,
    /// Shape of the recursion when the site calls back into its own recursive
    /// component. Descriptive only: the enclosing summary stays `Unknown`.
    pub recurrence: Option<Recurrence>,
    /// The site materialises a copy of existing data (slice, concatenation,
    /// container construction, comprehension or temporary literal).
    pub copies: bool,
    /// An operand object may be reachable through two distinct names.
    pub may_alias: bool,
}

/// How the decreasing argument of a recursive call shrinks.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Shrink {
    /// `n - c` (or `xs[c:]`), `c >= 1`.
    Subtract(u64),
    /// `n // c` (or `n >> k`, `c = 2^k`), `c >= 2`.
    Divide(u64),
}

/// Structural recurrence of a recursive call site, read from the IR alone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recurrence {
    /// Calls into the recursive component per activation.
    pub branches: u32,
    /// Slowest shrink over those calls; `None` without a visible decreasing
    /// measure (or a base-case guard), i.e. an unbounded recursion.
    pub shrink: Option<Shrink>,
}

impl Recurrence {
    /// Exponent cap of exponential recursion trees, keeping canonical
    /// magnitudes finite in `f32` and far above any cubic magnitude.
    pub const MAX_EXPONENT: f64 = 30.0;

    /// Recursion depth at size `n`, `None` when unbounded.
    pub fn depth_at(&self, n: f64) -> Option<f64> {
        let n = n.max(1.0);
        Some(
            match self.shrink? {
                Shrink::Subtract(c) => n / c.max(1) as f64,
                Shrink::Divide(c) => n.ln() / (c.max(2) as f64).ln(),
            }
            .max(1.0),
        )
    }

    /// Activations of the recursion tree at size `n`, `None` when unbounded.
    pub fn calls_at(&self, n: f64) -> Option<f64> {
        let depth = self.depth_at(n)?;
        let branches = f64::from(self.branches.max(1));
        Some(if self.branches <= 1 {
            depth
        } else {
            branches.powf(depth.min(Self::MAX_EXPONENT))
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpaqueDependency {
    pub function: FnId,
    pub inst: InstId,
    pub span: Span,
    pub symbol: SymbolId,
    pub reason: String,
    pub target: Option<String>,
    pub affects_cpu: bool,
    pub affects_memory: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CallPathTrace {
    pub caller: FnId,
    pub callee: FnId,
    pub caller_site: InstId,
    pub caller_span: Span,
    pub function_path: Vec<FnId>,
    pub steps: Vec<CallPathFrame>,
    pub loop_factors: Vec<AmplificationFactor>,
    pub amplified_cpu: SymbolicCost,
    pub amplified_cumulative_alloc_bytes: SymbolicCost,
    pub amplified_peak_extra_bytes: SymbolicCost,
    pub description: String,
}
