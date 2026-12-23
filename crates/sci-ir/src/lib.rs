//! Shared, serializable semantic IR and its invariants.

mod canonical;
mod frontend;
mod knowledge;
mod metrics;
mod model;
mod validate;

pub use canonical::to_canonical_json;
pub use frontend::{Dialect, Frontend, Input, Lowered};
pub use knowledge::{symbol_id, JoinDomain, Knowledge};
pub use metrics::{FactCounts, ResolutionMetrics};
pub use model::*;
pub use validate::{validate, ValidationError};
