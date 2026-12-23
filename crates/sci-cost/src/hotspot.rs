//! Actionable optimality diagnostics.

use crate::catalog::Precondition;
use crate::symbolic::{BoundExpr, CostBound, OptimalityGap};
use sci_ir::{FnId, InstId, Span};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AntiPattern {
    NestedLinearMembership,
    LoopInvariantRegexCompile,
    StringConcatInLoop,
    RepeatedDfConcat,
    PrematureCollect,
    RowwiseIterrows,
    AvoidableLoopCopy,
}

impl AntiPattern {
    pub fn rule_id(self) -> &'static str {
        match self {
            Self::NestedLinearMembership => "cost.nested-linear-membership",
            Self::LoopInvariantRegexCompile => "cost.loop-invariant-regex-compile",
            Self::StringConcatInLoop => "cost.string-concat-in-loop",
            Self::RepeatedDfConcat => "cost.repeated-df-concat",
            Self::PrematureCollect => "cost.premature-collect",
            Self::RowwiseIterrows => "cost.rowwise-iterrows",
            Self::AvoidableLoopCopy => "cost.avoidable-loop-copy",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::NestedLinearMembership => "nested_linear_membership",
            Self::LoopInvariantRegexCompile => "loop_invariant_regex_compile",
            Self::StringConcatInLoop => "string_concat_in_loop",
            Self::RepeatedDfConcat => "repeated_df_concat",
            Self::PrematureCollect => "premature_collect",
            Self::RowwiseIterrows => "rowwise_iterrows",
            Self::AvoidableLoopCopy => "avoidable_loop_copy",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AmplificationStepKind {
    Loop,
    Call,
    Intrinsic,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AmplificationStep {
    pub kind: AmplificationStepKind,
    pub function: FnId,
    pub site: Option<InstId>,
    pub span: Span,
    pub description: String,
    pub bound: Option<BoundExpr>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OptimizationHotspot {
    pub kind: AntiPattern,
    pub rule_id: String,
    pub function: FnId,
    pub intrinsic_function: FnId,
    pub intrinsic_inst: InstId,
    pub intrinsic_span: Span,
    pub amplification_path: Vec<AmplificationStep>,
    pub before_class: String,
    pub after_class: String,
    pub before_cpu: CostBound,
    pub after_cpu: CostBound,
    pub before_ram_cumulative: CostBound,
    pub after_ram_cumulative: CostBound,
    pub optimality_gap: OptimalityGap,
    pub preconditions: Vec<Precondition>,
    pub recommendation: String,
    pub target: String,
}
