//! Opt-in deterministic cost contracts, independent of the v2 analysis.
pub mod catalog;
pub mod expr;
pub mod graph;
pub mod pareto;
pub mod rational;
pub mod units;

pub use catalog::{
    load_embedded, parse_cost_expr, Binding, CallFact, CatalogEntry, CatalogError, CatalogFile,
    CatalogKind, CatalogV3, CostText6, EntryRules, Predicate, ResultKind, Tri, Version, VersionReq,
};
pub use expr::{normalize, Atom, Domain, Expr, Mono, SymbolId};
pub use graph::{
    analyze_v3, function_target, kinds, tags, ExternalCosts, Facts, Finding, NoExternalCosts,
    ReportV3, SiteKey,
};
pub use pareto::{
    aggravations, compare_bounds, dominates, frontier, shapes_of_expr, CostComparison6, Shape,
    UnitComparison, Verdict6,
};
pub use rational::Rat;
pub use units::{Bound, Cause, Cost6, Unit6};
