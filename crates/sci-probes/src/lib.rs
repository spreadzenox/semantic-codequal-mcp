//! Offline verification and lookup of pinned behavioral probe verdicts.
//!
//! `data/verdicts.json` is produced by `ml/sci_probes` from two independent
//! clean Docker passes and pinned by SHA-256 in `manifest.rs`. Probes can
//! refute a law; authorization also requires an independent formal proof of
//! every conditional obligation.

mod laws;
mod manifest;

pub use laws::{permits, permits_pair, Cell, LawSet, Verdict};
pub use manifest::{load_embedded, load_verified, ProbeError};
