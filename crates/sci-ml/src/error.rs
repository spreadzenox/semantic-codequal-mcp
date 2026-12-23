//! Error types for immutable model loading and runtime inference.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    Unavailable(String),
    ManifestInvalid(String),
    PathTraversal(String),
    SymlinkEscape(String),
    BudgetExceeded(String),
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    DigestMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    FeaturesInvalid(String),
    CalibrationInvalid(String),
    AuditFailed(String),
    OnnxInvalid(String),
    OnnxOperator(String),
    OnnxOpset {
        expected: u32,
        actual: u32,
    },
    InvalidInput(String),
    IndexFull {
        limit: usize,
    },
    IndexCorrupt(String),
}

impl ModelError {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable(reason.into())
    }

    /// A failed or unavailable model is never reported as available.
    pub fn ml_available(&self) -> bool {
        false
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => "model_unavailable",
            Self::ManifestInvalid(_) => "manifest_invalid",
            Self::PathTraversal(_) => "path_traversal",
            Self::SymlinkEscape(_) => "symlink_escape",
            Self::BudgetExceeded(_) => "budget_exceeded",
            Self::SizeMismatch { .. } => "size_mismatch",
            Self::DigestMismatch { .. } => "digest_mismatch",
            Self::FeaturesInvalid(_) => "features_invalid",
            Self::CalibrationInvalid(_) => "calibration_invalid",
            Self::AuditFailed(_) => "audit_failed",
            Self::OnnxInvalid(_) => "onnx_invalid",
            Self::OnnxOperator(_) => "onnx_operator",
            Self::OnnxOpset { .. } => "onnx_opset",
            Self::InvalidInput(_) => "invalid_input",
            Self::IndexFull { .. } => "index_full",
            Self::IndexCorrupt(_) => "index_corrupt",
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(f, "model unavailable: {reason}"),
            Self::ManifestInvalid(reason) => write!(f, "invalid manifest: {reason}"),
            Self::PathTraversal(path) => write!(f, "unsafe relative path: {path}"),
            Self::SymlinkEscape(path) => write!(f, "path escapes model directory: {path}"),
            Self::BudgetExceeded(reason) => write!(f, "model budget exceeded: {reason}"),
            Self::SizeMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "size mismatch for {path}: expected {expected}, got {actual}"
            ),
            Self::DigestMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "sha256 mismatch for {path}: expected {expected}, got {actual}"
            ),
            Self::FeaturesInvalid(reason) => write!(f, "invalid features.json: {reason}"),
            Self::CalibrationInvalid(reason) => {
                write!(f, "invalid calibration.json: {reason}")
            }
            Self::AuditFailed(reason) => write!(f, "model audit failed: {reason}"),
            Self::OnnxInvalid(reason) => write!(f, "invalid ONNX graph: {reason}"),
            Self::OnnxOperator(op) => write!(f, "disallowed ONNX operator: {op}"),
            Self::OnnxOpset { expected, actual } => {
                write!(
                    f,
                    "unsupported ONNX opset: expected {expected}, got {actual}"
                )
            }
            Self::InvalidInput(reason) => write!(f, "invalid model input: {reason}"),
            Self::IndexFull { limit } => write!(f, "vector index is full (limit {limit})"),
            Self::IndexCorrupt(reason) => write!(f, "corrupt vector index: {reason}"),
        }
    }
}

impl std::error::Error for ModelError {}
