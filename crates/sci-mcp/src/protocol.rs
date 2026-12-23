//! MCP protocol revision profiles negotiated by the SCI server.
//!
//! Frozen contract: the revision list mirrors
//! [`sci_core::SUPPORTED_MCP_REVISIONS`] (newest first); per-revision
//! behaviour is added on top of these profiles.
//!
//! # What `rmcp 3.15.0` already does, and what this module adds
//!
//! Verified against the locked SDK (`src/model.rs`, `src/model/meta.rs`,
//! `src/service/server.rs`, `src/handler/server.rs`):
//!
//! * **`2026-07-28`** — `serve_server` accepts a first request *without*
//!   `initialize` when its `_meta` carries both
//!   `io.modelcontextprotocol/protocolVersion` and
//!   `io.modelcontextprotocol/clientCapabilities`
//!   ([`RequestMetaObject::missing_required_keys`]; a value of the wrong type
//!   counts as missing). A first request without them is answered with
//!   `-32602` and the connection stays open; a first request naming a version
//!   outside [`supported_protocol_versions`] is answered with `-32022`. After
//!   that, every request is validated again by the blanket `Service` impl of
//!   `ServerHandler` (`validate_request_meta`). `rmcp` adds `resultType` and
//!   the cache hints to the results itself. It does **not** reject a
//!   per-request version that disagrees with the lifecycle the connection is
//!   on (a request naming `2025-11-25` without any `initialize`, or naming
//!   `2026-07-28` inside a session negotiated over `initialize`):
//!   [`resolve_request_profile`] rejects those as conflicts.
//! * **`2025-11-25`** — the newest revision with an `initialize` handshake
//!   (`ProtocolVersion::LATEST_WITH_INITIALIZE`). `rmcp` echoes a supported
//!   requested version and otherwise answers with the newest supported
//!   handshake version; `notifications/initialized` is not awaited (no init
//!   gate). `rmcp` strips `resultType` and cache hints for these peers but
//!   keeps `outputSchema` and `structuredContent`.
//! * **`2024-11-05`** — `rmcp` treats it like any pre-`2026-07-28` peer and
//!   would still emit `outputSchema` and `structuredContent`, which only
//!   appeared in `2025-06-18`. [`ProtocolProfile::shape_tool`] and
//!   [`ProtocolProfile::tool_result`] drop them so legacy clients receive the
//!   `2024-11-05` wire shape: readable JSON in a single text content block.

use rmcp::model::{
    CallToolResult, ContentBlock, ErrorCode, ErrorData, ProtocolVersion, RequestMetaObject,
};
use serde_json::{json, Value};

/// One supported MCP protocol revision.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ProtocolProfile {
    V2026_07_28,
    V2025_11_25,
    V2024_11_05,
}

/// Every supported profile, newest first.
pub const SUPPORTED_PROFILES: [ProtocolProfile; 3] = [
    ProtocolProfile::V2026_07_28,
    ProtocolProfile::V2025_11_25,
    ProtocolProfile::V2024_11_05,
];

/// `rmcp` protocol versions of [`SUPPORTED_PROFILES`], in the same order.
static SUPPORTED_VERSIONS: [ProtocolVersion; 3] = [
    ProtocolVersion::V_2026_07_28,
    ProtocolVersion::V_2025_11_25,
    ProtocolVersion::V_2024_11_05,
];

/// The versions the server advertises and accepts, newest first. Anything
/// else (`2025-03-26`, `2025-06-18`, `2099-01-01`, ...) named in a request's
/// `_meta` is rejected with [`ErrorCode::UNSUPPORTED_PROTOCOL_VERSION`].
pub fn supported_protocol_versions() -> &'static [ProtocolVersion] {
    &SUPPORTED_VERSIONS
}

/// Request `_meta` key naming the protocol revision of one request (SEP-2575).
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
/// Request `_meta` key carrying the client capabilities of one request (SEP-2575).
pub const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

/// How a revision establishes the protocol lifecycle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifecycle {
    /// `initialize` → `notifications/initialized`, then requests.
    InitializeHandshake,
    /// No handshake: every request carries its own `_meta` context.
    PerRequestMeta,
}

/// The wire contract of one revision, as far as the SCI tools use it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevisionContract {
    pub lifecycle: Lifecycle,
    /// Every request must carry [`META_PROTOCOL_VERSION`] and
    /// [`META_CLIENT_CAPABILITIES`].
    pub request_meta_required: bool,
    /// `tools/list` declares each tool's `outputSchema`.
    pub output_schema: bool,
    /// `tools/call` returns `structuredContent` next to the text fallback.
    pub structured_content: bool,
    /// Results carry the `resultType` discriminator (added by `rmcp`).
    pub result_type: bool,
}

impl ProtocolProfile {
    /// The newest supported revision.
    pub const LATEST: Self = SUPPORTED_PROFILES[0];

    /// The `protocolVersion` string of this revision.
    pub const fn revision(self) -> &'static str {
        match self {
            Self::V2026_07_28 => "2026-07-28",
            Self::V2025_11_25 => "2025-11-25",
            Self::V2024_11_05 => "2024-11-05",
        }
    }

    /// Parse an exact `protocolVersion` string.
    pub fn parse(revision: &str) -> Option<Self> {
        SUPPORTED_PROFILES
            .into_iter()
            .find(|profile| profile.revision() == revision)
    }

    /// The matching `rmcp` protocol version.
    pub fn protocol_version(self) -> ProtocolVersion {
        match self {
            Self::V2026_07_28 => ProtocolVersion::V_2026_07_28,
            Self::V2025_11_25 => ProtocolVersion::V_2025_11_25,
            Self::V2024_11_05 => ProtocolVersion::V_2024_11_05,
        }
    }

    /// The wire contract of this revision.
    pub const fn contract(self) -> RevisionContract {
        match self {
            Self::V2026_07_28 => RevisionContract {
                lifecycle: Lifecycle::PerRequestMeta,
                request_meta_required: true,
                output_schema: true,
                structured_content: true,
                result_type: true,
            },
            Self::V2025_11_25 => RevisionContract {
                lifecycle: Lifecycle::InitializeHandshake,
                request_meta_required: false,
                output_schema: true,
                structured_content: true,
                result_type: false,
            },
            Self::V2024_11_05 => RevisionContract {
                lifecycle: Lifecycle::InitializeHandshake,
                request_meta_required: false,
                output_schema: false,
                structured_content: false,
                result_type: false,
            },
        }
    }

    /// Whether this revision needs `initialize` before any other request.
    pub const fn requires_initialize(self) -> bool {
        matches!(self.contract().lifecycle, Lifecycle::InitializeHandshake)
    }

    /// The profile whose wire shape serves a session that negotiated
    /// `version` without naming it per request.
    ///
    /// Supported revisions map to themselves. The stateless HTTP transport of
    /// `rmcp` derives the session version from the `MCP-Protocol-Version`
    /// header and assumes `2025-03-26` when it is absent; those two older
    /// revisions known to `rmcp` are served with the closest shape:
    /// `2025-03-26` predates structured tool output (legacy text shape),
    /// `2025-06-18` introduced it. Any other version has no profile.
    pub fn for_session(version: &ProtocolVersion) -> Option<Self> {
        Self::parse(version.as_str()).or_else(|| {
            if *version == ProtocolVersion::V_2025_03_26 {
                Some(Self::V2024_11_05)
            } else if *version == ProtocolVersion::V_2025_06_18 {
                Some(Self::V2025_11_25)
            } else {
                None
            }
        })
    }

    /// Shape one `tools/list` entry for this revision: revisions before
    /// structured output never see `outputSchema` (nor any other field newer
    /// than `name`, `description` and `inputSchema`).
    pub fn shape_tool(self, mut tool: rmcp::model::Tool) -> rmcp::model::Tool {
        if !self.contract().output_schema {
            tool.output_schema = None;
            tool.title = None;
            tool.annotations = None;
            tool.icons = None;
            tool.meta = None;
        }
        tool
    }

    /// A completed engine response. The text block always holds the same
    /// compact JSON document, so every revision reads identical bytes; only
    /// revisions with structured output add `structuredContent`.
    pub fn tool_result(self, json: Value, is_error: bool) -> CallToolResult {
        match (self.contract().structured_content, is_error) {
            (true, false) => CallToolResult::structured(json),
            (true, true) => CallToolResult::structured_error(json),
            (false, false) => CallToolResult::success(vec![ContentBlock::text(json.to_string())]),
            (false, true) => CallToolResult::error(vec![ContentBlock::text(json.to_string())]),
        }
    }

    /// A tool-level failure without an engine envelope (engine error,
    /// capacity, ...). Plain text with `isError: true` is valid in every
    /// revision and never contradicts a declared `outputSchema`.
    pub fn tool_failure(self, message: impl Into<String>) -> CallToolResult {
        CallToolResult::error(vec![ContentBlock::text(message.into())])
    }
}

/// Why a request's `_meta` cannot be served. Each variant maps to one
/// deterministic JSON-RPC error code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MetaError {
    /// Required `_meta` keys are absent or have the wrong type (`-32602`).
    MissingOrMalformed(Vec<&'static str>),
    /// The named version is not one of [`SUPPORTED_PROFILES`] (`-32022`).
    UnsupportedVersion(String),
    /// The request names a version other than the one its session
    /// negotiated over `initialize` (`-32602`).
    VersionConflict {
        requested: String,
        negotiated: String,
    },
    /// The request names a handshake revision on a connection that never
    /// ran `initialize` (`-32602`).
    InitializeRequired(String),
}

impl MetaError {
    /// The JSON-RPC error code of this failure.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::UnsupportedVersion(_) => ErrorCode::UNSUPPORTED_PROTOCOL_VERSION,
            Self::MissingOrMalformed(_)
            | Self::VersionConflict { .. }
            | Self::InitializeRequired(_) => ErrorCode::INVALID_PARAMS,
        }
    }

    /// The JSON-RPC error object. Messages for the failures `rmcp` also
    /// detects are byte-identical to its own, so the answer does not depend
    /// on which layer catches the request first.
    pub fn to_error_data(&self) -> ErrorData {
        match self {
            Self::MissingOrMalformed(keys) => ErrorData::invalid_params(
                format!(
                    "request _meta is missing or has malformed required fields: {}",
                    keys.join(", ")
                ),
                None,
            ),
            Self::UnsupportedVersion(requested) => ErrorData::unsupported_protocol_version(
                version_from_str(requested),
                supported_protocol_versions(),
            ),
            Self::VersionConflict {
                requested,
                negotiated,
            } => ErrorData::invalid_params(
                format!(
                    "request _meta protocolVersion {requested} conflicts with the negotiated protocol version {negotiated}"
                ),
                Some(json!({"requested": requested, "negotiated": negotiated})),
            ),
            Self::InitializeRequired(requested) => ErrorData::invalid_params(
                format!(
                    "protocol version {requested} requires the initialize handshake; requests without initialize must name {}",
                    ProtocolProfile::V2026_07_28.revision()
                ),
                Some(json!({
                    "requested": requested,
                    "supported": [ProtocolProfile::V2026_07_28.revision()],
                })),
            ),
        }
    }
}

impl From<MetaError> for ErrorData {
    fn from(error: MetaError) -> Self {
        error.to_error_data()
    }
}

/// Any string decodes into a (possibly unknown) `rmcp` protocol version.
fn version_from_str(value: &str) -> ProtocolVersion {
    serde_json::from_value(Value::String(value.to_owned()))
        .expect("any JSON string decodes into a ProtocolVersion")
}

/// Resolve the profile that serves one request, validating its `_meta`.
///
/// `negotiated` is the version the session agreed on over `initialize` (or,
/// on stateless HTTP, the `MCP-Protocol-Version` header); `None` means the
/// connection never ran `initialize` and uses the per-request lifecycle.
///
/// # Errors
///
/// * an unsupported `_meta` version → [`MetaError::UnsupportedVersion`];
/// * per-request lifecycle (or a `2026-07-28` request) without both required
///   keys → [`MetaError::MissingOrMalformed`];
/// * per-request lifecycle naming a handshake revision →
///   [`MetaError::InitializeRequired`];
/// * a `_meta` version different from the negotiated one →
///   [`MetaError::VersionConflict`].
pub fn resolve_request_profile(
    meta: &RequestMetaObject,
    negotiated: Option<&ProtocolVersion>,
) -> Result<ProtocolProfile, MetaError> {
    let requested = meta.protocol_version();
    let requested_profile = match &requested {
        Some(version) => Some(
            ProtocolProfile::parse(version.as_str())
                .ok_or_else(|| MetaError::UnsupportedVersion(version.to_string()))?,
        ),
        None => None,
    };
    let missing = || {
        let missing = meta.missing_required_keys(&ProtocolVersion::V_2026_07_28);
        if missing.is_empty() {
            Ok(())
        } else {
            Err(MetaError::MissingOrMalformed(missing))
        }
    };
    let profile = match negotiated {
        None => {
            missing()?;
            let profile = requested_profile.expect("protocol version checked above");
            if profile.requires_initialize() {
                return Err(MetaError::InitializeRequired(profile.revision().to_owned()));
            }
            profile
        }
        Some(negotiated) => {
            if let Some(requested) = &requested {
                if requested != negotiated {
                    return Err(MetaError::VersionConflict {
                        requested: requested.to_string(),
                        negotiated: negotiated.to_string(),
                    });
                }
            }
            match requested_profile {
                Some(profile) => profile,
                None => ProtocolProfile::for_session(negotiated)
                    .ok_or_else(|| MetaError::UnsupportedVersion(negotiated.to_string()))?,
            }
        }
    };
    if profile.contract().request_meta_required {
        missing()?;
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::JsonObject;

    fn meta(value: Value) -> RequestMetaObject {
        let object: JsonObject = serde_json::from_value(value).unwrap();
        RequestMetaObject::from(object)
    }

    fn inline(version: &str) -> RequestMetaObject {
        meta(json!({META_PROTOCOL_VERSION: version, META_CLIENT_CAPABILITIES: {}}))
    }

    #[test]
    fn profiles_mirror_core_revisions() {
        let revisions = SUPPORTED_PROFILES.map(ProtocolProfile::revision);
        assert_eq!(revisions, sci_core::SUPPORTED_MCP_REVISIONS);
        for profile in SUPPORTED_PROFILES {
            assert_eq!(ProtocolProfile::parse(profile.revision()), Some(profile));
        }
        assert_eq!(ProtocolProfile::parse("2025-03-26"), None);
        assert_eq!(ProtocolProfile::LATEST, ProtocolProfile::V2026_07_28);
    }

    #[test]
    fn profiles_mirror_rmcp_versions() {
        let versions: Vec<&str> = supported_protocol_versions()
            .iter()
            .map(ProtocolVersion::as_str)
            .collect();
        assert_eq!(versions, sci_core::SUPPORTED_MCP_REVISIONS);
        for profile in SUPPORTED_PROFILES {
            let version = profile.protocol_version();
            assert_eq!(version.as_str(), profile.revision());
            assert!(ProtocolVersion::KNOWN_VERSIONS.contains(&version));
            assert_eq!(version.has_initialize(), profile.requires_initialize());
        }
        assert_eq!(
            RequestMetaObject::DRAFT_REQUIRED_KEYS,
            [META_PROTOCOL_VERSION, META_CLIENT_CAPABILITIES]
        );
        assert_eq!(
            ProtocolVersion::LATEST_WITH_INITIALIZE,
            ProtocolProfile::V2025_11_25.protocol_version()
        );
    }

    #[test]
    fn contracts_describe_each_revision() {
        let latest = ProtocolProfile::V2026_07_28.contract();
        assert_eq!(latest.lifecycle, Lifecycle::PerRequestMeta);
        assert!(latest.request_meta_required && latest.structured_content && latest.result_type);
        let current = ProtocolProfile::V2025_11_25.contract();
        assert_eq!(current.lifecycle, Lifecycle::InitializeHandshake);
        assert!(current.output_schema && current.structured_content);
        assert!(!current.request_meta_required && !current.result_type);
        let legacy = ProtocolProfile::V2024_11_05.contract();
        assert_eq!(legacy.lifecycle, Lifecycle::InitializeHandshake);
        assert!(!legacy.output_schema && !legacy.structured_content);
    }

    #[test]
    fn per_request_lifecycle_validates_meta() {
        assert_eq!(
            resolve_request_profile(&inline("2026-07-28"), None),
            Ok(ProtocolProfile::V2026_07_28)
        );
        let keys = vec![META_PROTOCOL_VERSION, META_CLIENT_CAPABILITIES];
        assert_eq!(
            resolve_request_profile(&RequestMetaObject::new(), None),
            Err(MetaError::MissingOrMalformed(keys))
        );
        assert_eq!(
            resolve_request_profile(&meta(json!({META_PROTOCOL_VERSION: "2026-07-28"})), None),
            Err(MetaError::MissingOrMalformed(vec![
                META_CLIENT_CAPABILITIES
            ]))
        );
        // Type mismatches count as missing, like rmcp's own accessors.
        let malformed =
            meta(json!({META_PROTOCOL_VERSION: 20260728, META_CLIENT_CAPABILITIES: "all"}));
        assert_eq!(
            resolve_request_profile(&malformed, None),
            Err(MetaError::MissingOrMalformed(vec![
                META_PROTOCOL_VERSION,
                META_CLIENT_CAPABILITIES
            ]))
        );
        for unknown in ["2025-03-26", "2099-01-01"] {
            let error = resolve_request_profile(&inline(unknown), None).unwrap_err();
            assert_eq!(error, MetaError::UnsupportedVersion(unknown.into()));
            assert_eq!(error.code(), ErrorCode::UNSUPPORTED_PROTOCOL_VERSION);
        }
        for handshake in ["2025-11-25", "2024-11-05"] {
            let error = resolve_request_profile(&inline(handshake), None).unwrap_err();
            assert_eq!(error, MetaError::InitializeRequired(handshake.into()));
            assert_eq!(error.code(), ErrorCode::INVALID_PARAMS);
        }
    }

    #[test]
    fn negotiated_sessions_reject_conflicts() {
        let negotiated = ProtocolVersion::V_2025_11_25;
        assert_eq!(
            resolve_request_profile(&RequestMetaObject::new(), Some(&negotiated)),
            Ok(ProtocolProfile::V2025_11_25)
        );
        assert_eq!(
            resolve_request_profile(
                &RequestMetaObject::new(),
                Some(&ProtocolVersion::V_2024_11_05)
            ),
            Ok(ProtocolProfile::V2024_11_05)
        );
        assert_eq!(
            resolve_request_profile(&inline("2025-11-25"), Some(&negotiated)),
            Ok(ProtocolProfile::V2025_11_25)
        );
        let conflict = resolve_request_profile(&inline("2026-07-28"), Some(&negotiated));
        assert_eq!(
            conflict,
            Err(MetaError::VersionConflict {
                requested: "2026-07-28".into(),
                negotiated: "2025-11-25".into(),
            })
        );
        // A header-pinned 2026-07-28 session still needs the per-request keys.
        assert!(matches!(
            resolve_request_profile(
                &RequestMetaObject::new(),
                Some(&ProtocolVersion::V_2026_07_28)
            ),
            Err(MetaError::MissingOrMalformed(_))
        ));
        // rmcp's stateless HTTP default (no header) gets the legacy shape.
        assert_eq!(
            resolve_request_profile(
                &RequestMetaObject::new(),
                Some(&ProtocolVersion::V_2025_03_26)
            ),
            Ok(ProtocolProfile::V2024_11_05)
        );
    }

    #[test]
    fn error_data_is_deterministic() {
        let missing = MetaError::MissingOrMalformed(vec![META_CLIENT_CAPABILITIES]).to_error_data();
        assert_eq!(missing.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            missing.message,
            "request _meta is missing or has malformed required fields: io.modelcontextprotocol/clientCapabilities"
        );
        let unsupported = MetaError::UnsupportedVersion("2099-01-01".into()).to_error_data();
        assert_eq!(unsupported.code, ErrorCode::UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(
            unsupported.data,
            Some(json!({
                "requested": "2099-01-01",
                "supported": ["2026-07-28", "2025-11-25", "2024-11-05"],
            }))
        );
    }

    #[test]
    fn results_follow_the_profile() {
        let envelope = json!({"verdict": "PASS", "data": {"n": 1}});
        let text = envelope.to_string();
        for profile in SUPPORTED_PROFILES {
            for is_error in [false, true] {
                let result = profile.tool_result(envelope.clone(), is_error);
                let wire = serde_json::to_value(&result).unwrap();
                assert_eq!(wire["content"], json!([{"type": "text", "text": text}]));
                assert_eq!(wire["isError"], json!(is_error));
                assert_eq!(
                    wire.get("structuredContent"),
                    profile.contract().structured_content.then_some(&envelope)
                );
            }
        }
        let failure = ProtocolProfile::V2026_07_28.tool_failure("boom");
        assert_eq!(failure.is_error, Some(true));
        assert!(failure.structured_content.is_none());
    }

    #[test]
    fn legacy_tools_drop_recent_fields() {
        let schema: JsonObject = serde_json::from_value(json!({"type": "object"})).unwrap();
        let mut tool = rmcp::model::Tool::new("t", "d", schema.clone());
        tool.output_schema = Some(schema.into());
        let legacy =
            serde_json::to_value(ProtocolProfile::V2024_11_05.shape_tool(tool.clone())).unwrap();
        assert_eq!(
            legacy,
            json!({"name": "t", "description": "d", "inputSchema": {"type": "object"}})
        );
        for profile in [ProtocolProfile::V2026_07_28, ProtocolProfile::V2025_11_25] {
            let wire = serde_json::to_value(profile.shape_tool(tool.clone())).unwrap();
            assert_eq!(wire["outputSchema"], json!({"type": "object"}));
        }
    }
}
