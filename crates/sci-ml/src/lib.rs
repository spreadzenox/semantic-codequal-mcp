//! Immutable ONNX ABI v1/v2 runtime, calibration post-processing and vector index.

pub mod bundle;
pub mod config;
pub mod embeddings;
pub mod encoder;
pub mod error;
pub mod hotspot;
pub mod index;
pub mod maxsim;
mod onnx;
pub mod v2;
pub mod vectors;

pub use bundle::{
    CostInput, CostPrediction, CostVerdict, HeadDecision, ModelBundle, PairPrediction, PairView,
    PairViewOutput, ProjectionResult, QuantileEstimate, ViewsDecision, DEFAULT_BUNDLE_BUDGET_BYTES,
};
pub use config::{
    Calibration, FeatureSpec, Manifest, ManifestFile, RouteCalibration, BLAST_FEATURE_DIM,
    CONTEXT_DIM, COST_CLASSES, COST_FLAGS, COST_QUANTILES, EMBEDDING_DIM, FEATURE_DIM,
    IR_FEATURE_DIM, MODALITY_DIM, POOLED_DIM, PROJECTED_DIM, QUALITY_FEATURE_DIM, SITE_DIM,
    SITE_HIDDEN_DIM,
};
pub use embeddings::{EmbeddingStore, EMBEDDINGS_FORMAT};
pub use encoder::{head_tokens, Encoded, Encoder, EncoderMeta, ENCODER_FORMAT, HEAD_TOKENS};
pub use error::ModelError;
pub use hotspot::{HotspotGraph, HotspotModel, HotspotOutput, HOTSPOT_FILE};
pub use index::{LocalVectorIndex, VectorHit, VectorMetadata, INDEX_DIM, MAX_VECTORS};
pub use maxsim::{reference_maxsim, tiled_maxsim, MAXSIM_STATS};
pub use vectors::VectorCache;

/// Well-known ABI v1 feature layout: (projected diff/prod, MaxSim, BLAST, IR, quality).
pub const PAIR_LAYOUT: [(&str, usize); 5] = [
    ("projected", 256),
    ("maxsim", 8),
    ("blast", BLAST_FEATURE_DIM),
    ("ir", IR_FEATURE_DIM),
    ("quality", QUALITY_FEATURE_DIM),
];

/// Verify that the compiled layout sums to the pair graph input dimension.
pub const fn pair_layout_complete() -> bool {
    256 + 8 + BLAST_FEATURE_DIM + IR_FEATURE_DIM + QUALITY_FEATURE_DIM == FEATURE_DIM
}
