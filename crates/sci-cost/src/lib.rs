//! Deterministic nested CPU/memory cost analysis and optimality diagnostics.

mod analysis;
mod catalog;
mod cost;
mod hotspot;
mod loops;
mod symbolic;
pub mod v3;

pub use analysis::{
    analyze_module, analyze_module_with_source, build_loop_tree, AnalysisOptions,
    FunctionCostSummary, MatrixShape, ModuleCostAnalyzer, ModuleCostReport, SizeBound,
    ELEMENT_BYTES,
};
pub use catalog::{
    entry_bounds, AlternativeContract, CatalogDomain, CatalogEntry, CostSummary, Precondition,
    PreconditionKind, SummaryCatalog, COST_CATALOG_VERSION,
};
pub use cost::{
    AmplificationFactor, AmplificationKind, AmplifiedCost, CallPathFrame, CallPathTrace,
    IntrinsicCost, OpaqueDependency, Recurrence, Shrink, SiteCost,
};
pub use hotspot::{AmplificationStep, AmplificationStepKind, AntiPattern, OptimizationHotspot};
pub use loops::{LoopKind, LoopNestTree, LoopRegion};
pub use symbolic::{
    BoundExpr, ComplexityClass, CostBound, CostStatus, CostUnit, OpaqueCost, OptimalityGap,
    SymbolicCost,
};
