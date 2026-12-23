//! Content-addressed artifacts and atomically published repository snapshots.

mod git;
mod graph;
mod wire;

pub use git::{git_diff, git_files, Change, GitSnapshot, WORKTREE};
pub use graph::{
    dependency_digests, reverse_dependencies, stabilize_exports, strongly_connected_components,
    ExportDigests,
};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

pub const STORE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
    Io(std::io::Error),
    Git(String),
    Invalid(String),
    Conflict,
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(error) => error.fmt(out),
            Self::Json(error) => error.fmt(out),
            Self::Io(error) => error.fmt(out),
            Self::Git(message) | Self::Invalid(message) => out.write_str(message),
            Self::Conflict => out.write_str("the active snapshot changed during the build"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}
impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<std::string::FromUtf8Error> for Error {
    fn from(error: std::string::FromUtf8Error) -> Self {
        Self::Git(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn digest(value: &impl Serialize) -> String {
    // All internal callers pass ordinary records, ordered maps, and JSON values.
    let bytes = serde_json::to_vec(value).expect("serializable cache key");
    content_digest(&bytes)
}

pub fn content_digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtifactContext {
    pub domain: String,
    pub config_digest: String,
    pub frontend_version: String,
    pub ir_version: String,
    pub norm_version: String,
    pub model_version: String,
    pub verifier_version: String,
    pub assumptions_digest: String,
    pub profile_digest: String,
    pub params: serde_json::Value,
    /// Digest of the verified behavioral law set (`LawSet::embedded()`):
    /// any verdict change invalidates every artifact built under it.
    pub law_digest: String,
}

/// Lowercase hex digest of the embedded verified law set, or `"unverified"`
/// when the pinned registry fails to authenticate (no law is then usable).
pub fn law_digest() -> String {
    static DIGEST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DIGEST
        .get_or_init(|| {
            sci_norm::LawSet::embedded()
                .map(|laws| laws.digest_hex())
                .unwrap_or_else(|_| "unverified".into())
        })
        .clone()
}

/// IR schema versions of every frontend, part of each artifact context:
/// Python keeps the v1 reference path, every other frontend emits v2.
pub fn ir_versions() -> String {
    format!(
        "py={};polyglot={}",
        sci_ir::SCHEMA_VERSION,
        sci_ir::SCHEMA_VERSION_V2
    )
}

/// `(language, IR schema version)` of a unit from its path extension:
/// `("python", 1)`, `("typescript"|"javascript"|"go"|"rust", 2)`, or
/// `("none", 0)` for a file no frontend lowers.
pub fn unit_language(path: &str) -> (String, u32) {
    match sci_ir::Dialect::from_path(path) {
        Some(dialect) => {
            let language = dialect.language();
            let schema = if language == sci_ir::Language::Python {
                sci_ir::SCHEMA_VERSION
            } else {
                sci_ir::SCHEMA_VERSION_V2
            };
            let name = serde_json::to_value(language)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_else(|| "none".into());
            (name, schema)
        }
        None => ("none".into(), 0),
    }
}

impl ArtifactContext {
    pub fn normalization(
        config_digest: String,
        frontend_version: String,
        profile_digest: String,
    ) -> Self {
        Self {
            domain: "normalization".into(),
            config_digest,
            frontend_version,
            ir_version: ir_versions(),
            norm_version: sci_norm::NORM_VERSION.to_string(),
            model_version: "none".into(),
            verifier_version: "none".into(),
            assumptions_digest: "none".into(),
            profile_digest,
            params: serde_json::Value::Null,
            law_digest: law_digest(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtifactKey {
    pub unit_identity: String,
    pub code_digest: String,
    pub deps_scc_digest: String,
    /// Language of the unit (`unit_language`): the same bytes under another
    /// frontend never share an artifact.
    pub language: String,
    /// IR schema version the unit's frontend emits.
    pub ir_schema: u32,
    pub context: ArtifactContext,
}

impl ArtifactKey {
    pub fn digest(&self) -> String {
        content_digest(&self.canonical())
    }

    fn canonical(&self) -> Vec<u8> {
        let mut key = serde_json::to_value(self).expect("serializable artifact key");
        key.sort_all_objects();
        serde_json::to_vec(&("sci/artifact/1", key)).expect("serializable canonical key")
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DepKind {
    Definition,
    Import,
    Call,
    Summary,
    ExternalOpaque,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DepEdge {
    pub source: String,
    pub target: String,
    pub kind: DepKind,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct OpaqueScope {
    pub unit: String,
    pub scope: String,
    pub digest: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnitNode {
    pub path: String,
    pub code_digest: String,
    pub interface_digest: String,
    pub summary_digest: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SnapshotInput {
    pub revision: String,
    pub files: BTreeMap<String, String>,
    pub units: BTreeMap<String, UnitNode>,
    pub edges: BTreeSet<DepEdge>,
    pub opaque_scopes: BTreeSet<OpaqueScope>,
}

impl SnapshotInput {
    pub fn set_opaque_scope(&mut self, scope: OpaqueScope) {
        self.opaque_scopes
            .retain(|entry| entry.unit != scope.unit || entry.scope != scope.scope);
        self.opaque_scopes.insert(scope);
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileTopology {
    pub units: BTreeMap<String, UnitNode>,
    pub edges: BTreeSet<DepEdge>,
    pub opaque_scopes: BTreeSet<OpaqueScope>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub id: String,
    pub input: SnapshotInput,
    pub artifacts: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildResult {
    pub snapshot: Snapshot,
    pub changed_paths: BTreeSet<String>,
    pub invalidated: BTreeSet<String>,
    pub rebuilt: BTreeSet<String>,
}

pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(3))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        // SQLite reports the actual mode, including the special in-memory mode.
        let mode: String = connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if !matches!(mode.as_str(), "wal" | "memory") {
            return Err(Error::Invalid(format!(
                "could not enable SQLite WAL ({mode})"
            )));
        }
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => {
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.pragma_update(None, "user_version", STORE_SCHEMA_VERSION)?;
            }
            STORE_SCHEMA_VERSION => {}
            _ => {
                return Err(Error::Invalid(format!(
                    "unsupported SQLite schema {version}"
                )))
            }
        }
        tx.commit()?;
        Ok(Self { connection })
    }

    pub fn artifact(&self, digest: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .connection
            .query_row(
                "SELECT payload FROM artifacts WHERE digest = ?1",
                [digest],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn artifact_for_key(&self, key: &ArtifactKey) -> Result<Option<Vec<u8>>> {
        let bytes = key.canonical();
        let found: Option<(Vec<u8>, Vec<u8>)> = self
            .connection
            .query_row(
                "SELECT key, payload FROM artifacts WHERE digest = ?1",
                [content_digest(&bytes)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        found
            .map(|(stored, payload)| {
                if stored == bytes {
                    Ok(payload)
                } else {
                    Err(Error::Invalid("artifact key collision".into()))
                }
            })
            .transpose()
    }

    pub fn active_snapshot(&self) -> Result<Option<Snapshot>> {
        active_id(&self.connection)?
            .map(|id| self.snapshot(&id))
            .transpose()
            .map(Option::flatten)
    }

    pub fn contains_snapshot(&self, id: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM snapshots WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    pub fn snapshot(&self, id: &str) -> Result<Option<Snapshot>> {
        let Some(revision) = self
            .connection
            .query_row(
                "SELECT revision FROM snapshots WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut input = SnapshotInput {
            revision,
            ..SnapshotInput::default()
        };
        let mut artifacts = BTreeMap::new();
        let mut statement = self
            .connection
            .prepare("SELECT path, digest FROM snapshot_files WHERE snapshot = ?1")?;
        for entry in statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))? {
            let (path, digest) = entry?;
            input.files.insert(path, digest);
        }
        let mut statement = self.connection.prepare(
            "SELECT identity, path, code_digest, interface_digest, summary_digest, artifact FROM unit_nodes WHERE snapshot = ?1"
        )?;
        for entry in statement.query_map([id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                UnitNode {
                    path: row.get(1)?,
                    code_digest: row.get(2)?,
                    interface_digest: row.get(3)?,
                    summary_digest: row.get(4)?,
                },
                row.get(5)?,
            ))
        })? {
            let (unit, node, artifact) = entry?;
            artifacts.insert(unit.clone(), artifact);
            input.units.insert(unit, node);
        }
        for edge in records::<DepEdge>(
            &self.connection,
            id,
            "SELECT record FROM dep_edges WHERE snapshot = ?1",
        )? {
            input.edges.insert(edge);
        }
        for scope in records::<OpaqueScope>(
            &self.connection,
            id,
            "SELECT record FROM opaque_scopes WHERE snapshot = ?1",
        )? {
            input.opaque_scopes.insert(scope);
        }
        Ok(Some(Snapshot {
            id: id.into(),
            input,
            artifacts,
        }))
    }

    /// Build or reuse payloads using the candidate topology and export summaries
    /// provided by the caller. A missing target remains in the topology.
    pub fn update(
        &mut self,
        input: SnapshotInput,
        context: &ArtifactContext,
        changes: &[Change],
        build: impl FnMut(&str, &UnitNode, &ArtifactKey) -> Result<Vec<u8>>,
    ) -> Result<BuildResult> {
        self.update_with_check(input, context, changes, build, || Ok(()))
    }

    /// The check runs after all snapshot rows are written and before publication.
    /// Returning an error rolls back both the topology and any new artifacts.
    pub fn update_with_check(
        &mut self,
        input: SnapshotInput,
        context: &ArtifactContext,
        changes: &[Change],
        build: impl FnMut(&str, &UnitNode, &ArtifactKey) -> Result<Vec<u8>>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<BuildResult> {
        let previous = self.active_snapshot()?;
        self.publish(input, context, changes, previous, build, check)
    }

    /// Reuse unchanged file topology, resolve the candidate as a whole, then
    /// rebuild only cache misses. The resolver can refresh exported summaries
    /// and opaque-scope tokens against the files in the candidate.
    pub fn update_git(
        &mut self,
        git: &GitSnapshot,
        context: &ArtifactContext,
        mut inspect: impl FnMut(&str, &[u8]) -> Result<FileTopology>,
        resolve: impl FnOnce(&mut SnapshotInput, &BTreeMap<String, Vec<u8>>) -> Result<()>,
        build: impl FnMut(&str, &UnitNode, &ArtifactKey) -> Result<Vec<u8>>,
    ) -> Result<BuildResult> {
        let previous = self.active_snapshot()?;
        let mut input = SnapshotInput {
            revision: git.revision.clone(),
            ..SnapshotInput::default()
        };
        let reusable = previous
            .as_ref()
            .filter(|snapshot| !snapshot.artifacts.is_empty());
        let reusable = if let Some(snapshot) = reusable {
            let artifact = snapshot
                .artifacts
                .values()
                .next()
                .expect("nonempty snapshot");
            let key: Vec<u8> = self.connection.query_row(
                "SELECT key FROM artifacts WHERE digest = ?1",
                [artifact],
                |row| row.get(0),
            )?;
            let (_, key): (String, ArtifactKey) = serde_json::from_slice(&key)?;
            (key.context == *context).then_some(snapshot)
        } else {
            None
        };
        let mut reuse_paths = BTreeSet::new();
        for (path, bytes) in &git.files {
            let hash = content_digest(bytes);
            if reusable.is_some_and(|snapshot| snapshot.input.files.get(path) == Some(&hash)) {
                reuse_paths.insert(path);
            } else {
                let topology = inspect(path, bytes)?;
                for (id, unit) in topology.units {
                    if unit.path != *path || input.units.insert(id, unit).is_some() {
                        return Err(Error::Invalid(format!(
                            "invalid or duplicate unit under {path}"
                        )));
                    }
                }
                input.edges.extend(topology.edges);
                input.opaque_scopes.extend(topology.opaque_scopes);
            }
            input.files.insert(path.clone(), hash);
        }
        if let Some(snapshot) = reusable {
            let mut reuse_units = BTreeSet::new();
            for (id, unit) in &snapshot.input.units {
                if reuse_paths.contains(&unit.path) {
                    reuse_units.insert(id);
                    if input.units.insert(id.clone(), unit.clone()).is_some() {
                        return Err(Error::Invalid(format!("duplicate unit {id}")));
                    }
                }
            }
            input.edges.extend(
                snapshot
                    .input
                    .edges
                    .iter()
                    .filter(|edge| reuse_units.contains(&edge.source))
                    .cloned(),
            );
            input.opaque_scopes.extend(
                snapshot
                    .input
                    .opaque_scopes
                    .iter()
                    .filter(|scope| reuse_units.contains(&scope.unit))
                    .cloned(),
            );
        }
        resolve(&mut input, &git.files)?;
        self.publish(input, context, &git.changes, previous, build, || Ok(()))
    }

    fn publish(
        &mut self,
        input: SnapshotInput,
        context: &ArtifactContext,
        changes: &[Change],
        previous: Option<Snapshot>,
        mut build: impl FnMut(&str, &UnitNode, &ArtifactKey) -> Result<Vec<u8>>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<BuildResult> {
        validate_topology(&input)?;
        let mut changed_paths: BTreeSet<_> = changes
            .iter()
            .flat_map(Change::paths)
            .map(str::to_owned)
            .collect();
        if let Some(previous) = &previous {
            for path in previous.input.files.keys().chain(input.files.keys()) {
                if previous.input.files.get(path) != input.files.get(path) {
                    changed_paths.insert(path.clone());
                }
            }
        } else {
            changed_paths.extend(input.files.keys().cloned());
        }
        let dependencies = dependency_digests(&input);
        let mut artifacts = BTreeMap::new();
        let mut invalidated = BTreeSet::new();
        let mut rebuilt = BTreeSet::new();
        let mut new_artifacts = Vec::new();
        for (identity, node) in &input.units {
            let (language, ir_schema) = unit_language(&node.path);
            let key = ArtifactKey {
                unit_identity: identity.clone(),
                code_digest: node.code_digest.clone(),
                deps_scc_digest: dependencies[identity].clone(),
                language,
                ir_schema,
                context: context.clone(),
            };
            let digest = key.digest();
            if previous
                .as_ref()
                .and_then(|snapshot| snapshot.artifacts.get(identity))
                != Some(&digest)
            {
                invalidated.insert(identity.clone());
            }
            if self.artifact_for_key(&key)?.is_none() {
                let payload = build(identity, node, &key)?;
                rebuilt.insert(identity.clone());
                new_artifacts.push((digest.clone(), key, payload));
            }
            artifacts.insert(identity.clone(), digest);
        }
        if let Some(previous) = &previous {
            invalidated.extend(
                previous
                    .artifacts
                    .keys()
                    .filter(|unit| !artifacts.contains_key(*unit))
                    .cloned(),
            );
        }
        let id = digest(&("sci/snapshot/1", &input, &artifacts));
        let snapshot = Snapshot {
            id,
            input,
            artifacts,
        };
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if active_id(&tx)?.as_ref() != previous.as_ref().map(|snapshot| &snapshot.id) {
            return Err(Error::Conflict);
        }
        for (digest, key, payload) in new_artifacts {
            let key = key.canonical();
            let inserted = tx.execute(
                "INSERT INTO artifacts VALUES (?1, ?2, ?3) ON CONFLICT(digest) DO NOTHING",
                params![digest, key, payload],
            )?;
            if inserted == 0 {
                let existing: (Vec<u8>, Vec<u8>) = tx.query_row(
                    "SELECT key, payload FROM artifacts WHERE digest = ?1",
                    [digest],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                if existing != (key, payload) {
                    return Err(Error::Invalid("inconsistent immutable artifact".into()));
                }
            }
        }
        insert_snapshot(&tx, &snapshot)?;
        check()?;
        tx.execute(
            "INSERT INTO active_snapshot VALUES (1, ?1) ON CONFLICT(slot) DO UPDATE SET snapshot = excluded.snapshot",
            [&snapshot.id],
        )?;
        tx.commit()?;
        Ok(BuildResult {
            snapshot,
            changed_paths,
            invalidated,
            rebuilt,
        })
    }
}

fn active_id(connection: &Connection) -> Result<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT snapshot FROM active_snapshot WHERE slot = 1",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

fn records<T: serde::de::DeserializeOwned>(
    connection: &Connection,
    id: &str,
    sql: &str,
) -> Result<Vec<T>> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map([id], |row| row.get::<_, Vec<u8>>(0))?;
    rows.map(|row| Ok(serde_json::from_slice(&row?)?)).collect()
}

fn validate_topology(input: &SnapshotInput) -> Result<()> {
    for (identity, unit) in &input.units {
        if !input.files.contains_key(&unit.path) {
            return Err(Error::Invalid(format!("missing file for unit {identity}")));
        }
    }
    for source in input
        .edges
        .iter()
        .map(|edge| &edge.source)
        .chain(input.opaque_scopes.iter().map(|scope| &scope.unit))
    {
        if !input.units.contains_key(source) {
            return Err(Error::Invalid(format!(
                "missing dependency source {source}"
            )));
        }
    }
    Ok(())
}

fn insert_snapshot(tx: &Connection, snapshot: &Snapshot) -> Result<()> {
    let id = &snapshot.id;
    let input = &snapshot.input;
    let inserted = tx.execute(
        "INSERT INTO snapshots VALUES (?1, ?2) ON CONFLICT(id) DO NOTHING",
        params![id, input.revision],
    )?;
    if inserted == 0 {
        return Ok(());
    }
    let mut files = tx.prepare_cached("INSERT INTO snapshot_files VALUES (?1, ?2, ?3)")?;
    for (path, hash) in &input.files {
        files.execute(params![id, path, hash])?;
    }
    let mut nodes =
        tx.prepare_cached("INSERT INTO unit_nodes VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
    for (unit, node) in &input.units {
        nodes.execute(params![
            id,
            unit,
            node.path,
            node.code_digest,
            node.interface_digest,
            node.summary_digest,
            snapshot.artifacts[unit]
        ])?;
    }
    let mut edges = tx.prepare_cached("INSERT INTO dep_edges VALUES (?1, ?2, ?3, ?4)")?;
    for edge in &input.edges {
        edges.execute(params![
            id,
            edge.source,
            edge.target,
            serde_json::to_vec(edge)?
        ])?;
    }
    let mut scopes = tx.prepare_cached("INSERT INTO opaque_scopes VALUES (?1, ?2, ?3, ?4)")?;
    for scope in &input.opaque_scopes {
        scopes.execute(params![
            id,
            scope.unit,
            scope.scope,
            serde_json::to_vec(scope)?
        ])?;
    }
    Ok(())
}

#[cfg(test)]
mod polyglot_keys {
    use super::*;

    fn key(path: &str, context: ArtifactContext) -> ArtifactKey {
        let (language, ir_schema) = unit_language(path);
        ArtifactKey {
            unit_identity: "unit".into(),
            code_digest: content_digest(b"same bytes"),
            deps_scc_digest: content_digest(b"deps"),
            language,
            ir_schema,
            context,
        }
    }

    fn context() -> ArtifactContext {
        ArtifactContext::normalization("config".into(), "frontend".into(), "profile".into())
    }

    #[test]
    fn unit_languages_follow_the_frontends() {
        for (path, language, schema) in [
            ("a/b.py", "python", sci_ir::SCHEMA_VERSION),
            ("a/b.ts", "typescript", sci_ir::SCHEMA_VERSION_V2),
            ("a/b.tsx", "typescript", sci_ir::SCHEMA_VERSION_V2),
            ("a/b.mjs", "javascript", sci_ir::SCHEMA_VERSION_V2),
            ("a/b.jsx", "javascript", sci_ir::SCHEMA_VERSION_V2),
            ("a/b.go", "go", sci_ir::SCHEMA_VERSION_V2),
            ("a/b.rs", "rust", sci_ir::SCHEMA_VERSION_V2),
            ("a/b.txt", "none", 0),
        ] {
            assert_eq!(unit_language(path), (language.to_owned(), schema), "{path}");
        }
    }

    #[test]
    fn contexts_carry_ir_versions_and_the_law_digest() {
        let context = context();
        assert_eq!(context.ir_version, ir_versions());
        assert!(context
            .ir_version
            .contains(&format!("py={}", sci_ir::SCHEMA_VERSION)));
        assert!(context
            .ir_version
            .contains(&format!("polyglot={}", sci_ir::SCHEMA_VERSION_V2)));
        assert_eq!(context.law_digest, law_digest());
        assert_ne!(law_digest(), "unverified", "the embedded law set must load");
    }

    #[test]
    fn language_schema_and_laws_partition_artifacts() {
        let python = key("m.py", context());
        assert_eq!(python.digest(), key("n.py", context()).digest());
        // Same bytes under another frontend never share an artifact.
        let typescript = key("m.ts", context());
        assert_ne!(python.digest(), typescript.digest());
        assert_ne!(typescript.digest(), key("m.go", context()).digest());
        let mut schema = python.clone();
        schema.ir_schema += 1;
        assert_ne!(python.digest(), schema.digest());
        let mut laws = context();
        laws.law_digest = "another-law-set".into();
        assert_ne!(python.digest(), key("m.py", laws).digest());
        let mut ir = context();
        ir.ir_version = "py=1;polyglot=3".into();
        assert_ne!(python.digest(), key("m.py", ir).digest());
    }
}
