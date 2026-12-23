//! Snapshot-based static analysis for the CLI and MCP transports.

pub mod compare;
mod contract;
pub mod cost_v3;
mod doctor;
mod factorizable;
pub mod frontends;
mod index;
#[cfg(feature = "ml")]
pub mod ml;
/// Deterministic stand-in for the ML adapter when `sci-ml` is not compiled.
#[cfg(not(feature = "ml"))]
#[path = "ml/disabled.rs"]
pub mod ml;
mod policy;
mod polyglot;
mod polyglot_shape;
mod search;
mod snapshot;
mod staged;
pub mod verify_route;

pub use contract::{Chunk, FunctionRef, Query, Scope, Target, Tool, INSTRUCTIONS};

use compare::ProofResult;
use contract::Args;
use index::{Cache, Corpus, Interval};
use policy::Policy;
use search::{Class, Diff, SUMMARY_LIMIT};
use serde::Serialize;
use serde_json::{json, Map, Value};
use snapshot::{cache_dir, Repo, WORKTREE};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error {
    message: String,
    category: Category,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Category {
    Invalid,
    Infra,
    Timeout,
    Unsupported,
    Stale,
}

impl Error {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            category: Category::Invalid,
        }
    }
    fn infra(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            category: Category::Infra,
        }
    }
    fn unsupported(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            category: Category::Unsupported,
        }
    }
    fn stale() -> Self {
        Self {
            message: "The requested snapshot or compatible base index is unavailable.".into(),
            category: Category::Stale,
        }
    }
    fn timeout() -> Self {
        Self {
            message: "The analysis reached its time budget.".into(),
            category: Category::Timeout,
        }
    }
    pub fn is_invocation(&self) -> bool {
        self.category == Category::Invalid
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

macro_rules! infra_errors {
    ($($kind:ty),+) => {$(
        impl From<$kind> for Error {
            fn from(error:$kind) -> Self { Self::infra(error.to_string()) }
        }
    )+};
}

infra_errors!(
    std::io::Error,
    rusqlite::Error,
    sci_store::Error,
    sci_norm::Error,
    sci_blast::Error
);
impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::invalid(error.to_string())
    }
}

#[derive(Clone)]
pub struct Engine {
    root: PathBuf,
    running: Arc<AtomicUsize>,
}

pub struct Response {
    pub json: Value,
    pub blocking: bool,
}

/// Whether this build links the optional `sci-ml` adapter (`--features ml`).
pub const ML_FEATURE_ENABLED: bool = cfg!(feature = "ml");

/// MCP protocol revisions served by `sci-mcp`, newest first.
pub const SUPPORTED_MCP_REVISIONS: [&str; 3] = ["2026-07-28", "2025-11-25", "2024-11-05"];

/// Tree-sitter grammars compiled into this build.
const GRAMMARS: [&str; 5] = ["python", "typescript", "javascript", "go", "rust"];

/// Environment and installation diagnostics reported by `sci doctor --json`.
#[derive(Clone, Debug, Serialize)]
pub struct DoctorInfo {
    pub repo_root: String,
    pub git_available: bool,
    pub git_head: Option<String>,
    pub cache_path: String,
    pub cache_writable: bool,
    pub base_policy_loaded: bool,
    pub local_policy_loaded: bool,
    pub catalog_v3_digest: String,
    pub laws_digest: String,
    pub grammars: Vec<String>,
    pub z3_available: bool,
    pub z3_version: Option<String>,
    pub ml_compiled: bool,
    pub ml_status: String,
    pub deterministic_ready: bool,
}

/// Said by a check whose only remark is the rules file itself.
const POLICY_CHANGED: &str = "The only warning is about the rules file: .sci-gate.toml differs from the base revision, whose rules this check applied.";
const COMMIT_POLICY: &str = "Commit .sci-gate.toml for its rules to apply; until then each check says that the file changed.";

/// Said by a call that ran out of time because the repository has no index.
const NO_INDEX: &str = "This repository has no index yet, so this call had to read every file and ran out of time. Call index_repository once with {\"repo\": \".\", \"head\": \"WORKTREE\"} (a few seconds, up to a minute on a large repository; from a terminal: `sci index`), then repeat this call.";
/// Said by a call that ran out of time while reading what changed since the
/// index it started from.
const OLD_INDEX: &str = "This call ran out of time while reading the files that changed since the last index. Call index_repository with {\"repo\": \".\", \"head\": \"WORKTREE\"} to refresh it (from a terminal: `sci index`), then repeat this call.";

struct Partial {
    end: Instant,
    snapshot: Option<String>,
    blocks_unknown: bool,
    /// What to do next if the time runs out before a snapshot is ready: set
    /// when the call has to read files because no index names its snapshot.
    advice: Option<&'static str>,
    data: Map<String, Value>,
}

struct Deadline {
    start: Instant,
    cancelled: Arc<AtomicBool>,
    partial: Mutex<Partial>,
    today: String,
    git_child: Mutex<Option<rustix::process::Pid>>,
}

impl Deadline {
    fn end(&self) -> Instant {
        self.partial.lock().unwrap().end
    }
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) || Instant::now() >= self.end() {
            Err(Error::timeout())
        } else {
            Ok(())
        }
    }
    fn store_check(&self) -> sci_store::Result<()> {
        self.check()
            .map_err(|error| sci_store::Error::Invalid(error.to_string()))
    }
    fn progress(&self, key: &str, count: usize) {
        self.partial
            .lock()
            .unwrap()
            .data
            .insert(key.into(), json!(count));
    }
    fn snapshot(&self, id: &str) {
        self.partial.lock().unwrap().snapshot = Some(id.into());
    }
    /// Record that the snapshot of this call is not indexed: it is analysed
    /// over another index (`indexed`) or from nothing.
    fn reading(&self, indexed: bool) {
        let advice = &mut self.partial.lock().unwrap().advice;
        if !indexed {
            *advice = Some(NO_INDEX);
        } else if advice.is_none() {
            *advice = Some(OLD_INDEX);
        }
    }
    fn today(&self) -> &str {
        &self.today
    }
    /// Share of the time budget still available, in `[0, 1]`.
    #[cfg_attr(not(feature = "ml"), allow(dead_code))]
    fn remaining_fraction(&self) -> f64 {
        let end = self.end();
        let total = end.saturating_duration_since(self.start).as_secs_f64();
        if self.cancelled.load(Ordering::Acquire) || total <= 0.0 {
            return 0.0;
        }
        end.saturating_duration_since(Instant::now()).as_secs_f64() / total
    }
    /// Apply the policy budgets. A `deep` request (depth 2: the caller said it
    /// can wait for the code encoder; or the index a person asked for at the
    /// terminal) gets the widest budget of its kind.
    fn policy(&self, policy: &Policy, tool: Tool, deep: bool) {
        let mut partial = self.partial.lock().unwrap();
        let mut limit = match tool {
            Tool::ProveEquivalence => policy.config.formal_timeout_ms,
            tool if tool.repository_scale() => policy.config.index_timeout_ms,
            _ => policy.config.fast_timeout_ms,
        };
        if deep {
            limit = limit.max(if tool.repository_scale() {
                policy::MAX_INDEX_TIMEOUT_MS
            } else {
                policy::MAX_TIMEOUT_MS
            });
        }
        partial.end = partial.end.min(self.start + Duration::from_millis(limit));
        partial.blocks_unknown = policy.blocking("UNKNOWN");
    }
    fn timeout_response(&self, tool: Tool) -> Response {
        self.cancelled.store(true, Ordering::Release);
        if let Some(pid) = *self.git_child.lock().unwrap() {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
        let partial = self.partial.lock().unwrap();
        let mut response = envelope(tool, partial.snapshot.as_deref(), "PARTIAL");
        finish(
            &mut response,
            "UNKNOWN",
            "TIMEOUT",
            "The analysis reached its time budget.",
        );
        response["data"] = Value::Object(partial.data.clone());
        response["data"]["complete"] = json!(false);
        // The budget ran out while the repository was still being read: the
        // next call would run out the same way, unless an index is built.
        if let (None, Some(advice)) = (&partial.snapshot, partial.advice) {
            response["recommendation"] = json!(advice);
        }
        if tool == Tool::ProveEquivalence {
            response["data"]["relation"] = json!("unknown");
            response["data"]["backend"] = Value::Null;
            response["data"]["proof_artifact"] = Value::Null;
        }
        response["execution_time_ms"] = json!(elapsed(self.start));
        Response {
            json: response,
            blocking: tool != Tool::CheckDiff && partial.blocks_unknown,
        }
    }
}

struct Ticket(Arc<AtomicUsize>);

impl Drop for Ticket {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Engine {
    /// Authorize one canonical Git worktree root. The alias "app" and "."
    /// refer to this root from both CLI and MCP.
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().canonicalize()?;
        if !root.is_dir() {
            return Err(Error::invalid("the authorized root must be a directory"));
        }
        Ok(Self {
            root,
            running: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// The canonical authorized repository root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// For a server that will answer many requests: start loading, on a
    /// background thread, the models its configured depth needs. At depth 2
    /// that is the code encoder, a load of several seconds the first request
    /// would otherwise pay. Returns at once; does nothing at depths 0 and 1,
    /// when the working tree's policy caps the depth below 2 or cannot be
    /// read, and in a build without the learned models.
    pub fn warm_up(&self) {
        let policy = self.root.join(policy::POLICY_FILE);
        std::thread::spawn(move || {
            let bytes = std::fs::read(policy).ok();
            if let Ok(policy) = Policy::load(bytes.as_deref()) {
                ml::warm_up(policy.config.max_depth);
            }
        });
    }

    /// Installation diagnostics. Never spawns analysis work, never touches
    /// repository files (the cache probe creates and removes one uniquely
    /// named file), never reads secrets and never fails: missing pieces are
    /// reported as `false`/`None`. Child processes (`git`, `z3 --version`)
    /// run under short bounded timeouts.
    pub fn doctor_info(&self) -> DoctorInfo {
        doctor::info(&self.root)
    }

    /// Gate the staged change set: the frozen Git index versus `HEAD`,
    /// ignoring unstaged edits and untracked files, under the trusted policy
    /// of `HEAD`. Accepts `{"repo"?: string, "timeout_ms"?: integer >= 1}`.
    /// The response contract is documented in `src/staged.rs`.
    pub fn check_staged(&self, input: Value) -> Result<Response> {
        let args = staged::decode(input)?;
        self.authorize(&args.repo)?;
        let mut response = self.spawn(
            Tool::CheckDiff,
            args,
            Arc::new(AtomicBool::new(false)),
            staged::run,
        )?;
        response.json["tool"] = json!(staged::TOOL_NAME);
        Ok(response)
    }

    pub fn execute(&self, tool: Tool, input: Value) -> Result<Response> {
        self.execute_cancellable(tool, input, Arc::new(AtomicBool::new(false)))
    }

    /// Index the working tree for the person at the terminal (`sci index`,
    /// `sci init`): the same work as `index_repository` on `WORKTREE`, with
    /// the widest time budget instead of the one the policy gives an agent.
    /// `depth` and `timeout_ms` as in a request; at depth 2 the answer says
    /// in `data.ml.vectors` how many functions are encoded, and a repeated
    /// call resumes from the vector cache.
    pub fn index(&self, depth: Option<u8>, timeout_ms: Option<u64>) -> Result<Response> {
        let tool = Tool::IndexRepository;
        let mut input = json!({"repo": ".", "head": WORKTREE});
        if let Some(depth) = depth {
            input["depth"] = json!(depth);
        }
        if let Some(timeout_ms) = timeout_ms {
            input["timeout_ms"] = json!(timeout_ms);
        }
        let mut args = tool.decode(input)?;
        args.patient = true;
        self.spawn(
            tool,
            args,
            Arc::new(AtomicBool::new(false)),
            move |root, args, deadline| run(root, tool, args, deadline),
        )
    }

    pub fn execute_cancellable(
        &self,
        tool: Tool,
        input: Value,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Response> {
        let args = tool.decode(input)?;
        self.authorize(&args.repo)?;
        self.spawn(tool, args, cancelled, move |root, args, deadline| {
            run(root, tool, args, deadline)
        })
    }

    fn authorize(&self, repo: &str) -> Result<()> {
        if !matches!(repo, "." | "app")
            && Path::new(repo).canonicalize().ok().as_deref() != Some(self.root.as_path())
        {
            return Err(Error::invalid("repository is outside the authorized root"));
        }
        Ok(())
    }

    /// Run `work` on a bounded analysis thread under the tool's deadline.
    fn spawn(
        &self,
        tool: Tool,
        args: Args,
        cancelled: Arc<AtomicBool>,
        work: impl FnOnce(&Path, &Args, &Deadline) -> Result<Response> + Send + 'static,
    ) -> Result<Response> {
        let start = Instant::now();
        let ceiling = if tool.repository_scale() {
            policy::MAX_INDEX_TIMEOUT_MS
        } else {
            policy::MAX_TIMEOUT_MS
        };
        let deadline = Arc::new(Deadline {
            start,
            cancelled,
            today: policy::today(),
            partial: Mutex::new(Partial {
                end: start + Duration::from_millis(args.timeout_ms.unwrap_or(ceiling).min(ceiling)),
                snapshot: None,
                blocks_unknown: false,
                advice: None,
                data: Map::new(),
            }),
            git_child: Mutex::new(None),
        });
        let ticket = loop {
            if self
                .running
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < 4).then_some(n + 1)
                })
                .is_ok()
            {
                break Ticket(self.running.clone());
            }
            if deadline.check().is_err() {
                return Ok(deadline.timeout_response(tool));
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        let root = self.root.clone();
        let shared = deadline.clone();
        std::thread::Builder::new()
            .name("sci-analysis".into())
            .spawn(move || {
                let result = work(&root, &args, &shared);
                let _ = sender.send(result);
                drop(ticket);
            })?;
        loop {
            let remaining = deadline.end().saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining.min(Duration::from_millis(2))) {
                Ok(Ok(response)) => return Ok(response),
                Ok(Err(_)) if deadline.check().is_err() => {
                    return Ok(deadline.timeout_response(tool))
                }
                Ok(Err(error)) => return Err(error),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Error::infra("analysis worker exited unexpectedly"))
                }
                Err(mpsc::RecvTimeoutError::Timeout) if deadline.check().is_err() => {
                    return Ok(deadline.timeout_response(tool))
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn run(root: &Path, tool: Tool, args: &Args, deadline: &Deadline) -> Result<Response> {
    let repo = Repo::open(root)?;
    let dir = repo.git_dir(deadline)?;
    let base = args
        .base
        .as_deref()
        .map(|reference| repo.pin(reference, deadline))
        .transpose()?;
    let head = args
        .head
        .as_deref()
        .map(|reference| repo.pin(reference, deadline))
        .transpose()?;
    let policy_revision = base.as_deref().or(head.as_deref()).unwrap_or(WORKTREE);
    let policy_bytes = repo.policy_bytes(policy_revision, deadline)?;
    let mut policy = Policy::load(policy_bytes.as_deref())?;
    deadline.policy(
        &policy,
        tool,
        args.patient
            || tool.accepts_depth() && ml::Session::deep(args.depth, policy.config.max_depth),
    );
    deadline.check()?;
    if tool == Tool::CheckDiff {
        let head_policy = repo.policy_bytes(head.as_deref().expect("validated head"), deadline)?;
        policy.head_digest = Some(sci_store::content_digest(
            head_policy.as_deref().unwrap_or(b"sci/default-policy/1"),
        ));
    }
    let cache_path = cache_dir(&dir)?;
    let mut cache = Cache::open(&cache_path)?;
    let session = ml::Session::new(args.depth, policy.config.max_depth, Some(&cache_path));
    let result = dispatch(
        &repo,
        &mut cache,
        &policy,
        tool,
        args,
        base.as_deref(),
        head.as_deref(),
        deadline,
        &session,
    );
    let mut output = bypass(tool, result, deadline)?;
    deadline.check()?;
    output["execution_time_ms"] = json!(elapsed(deadline.start));
    let blocking = if tool == Tool::GetGateReport
        || (tool == Tool::CheckDiff && output["verdict"] == "UNKNOWN")
    {
        false
    } else {
        policy.blocking(output["verdict"].as_str().unwrap_or("UNKNOWN"))
    };
    Ok(Response {
        json: output,
        blocking,
    })
}

/// Report unsupported input and stale snapshots as a non-blocking
/// `UNKNOWN` verdict; propagate every other error.
fn bypass(tool: Tool, result: Result<Value>, deadline: &Deadline) -> Result<Value> {
    match result {
        Ok(value) => Ok(value),
        Err(error) if matches!(error.category, Category::Unsupported | Category::Stale) => {
            let partial = deadline.partial.lock().unwrap();
            let mut value = envelope(tool, partial.snapshot.as_deref(), "BYPASSED");
            let code = if error.category == Category::Stale {
                value["recommendation"] =
                    json!("Index the requested revision and retry with its snapshot ID.");
                "STALE_INDEX"
            } else {
                "UNSUPPORTED"
            };
            finish(&mut value, "UNKNOWN", code, &error.message);
            if tool == Tool::ProveEquivalence {
                value["data"] = json!({"relation":"unknown","proof_artifact":null,"backend":null});
            }
            Ok(value)
        }
        Err(error) => Err(error),
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    repo: &Repo,
    cache: &mut Cache,
    policy: &Policy,
    tool: Tool,
    args: &Args,
    base: Option<&str>,
    head: Option<&str>,
    deadline: &Deadline,
    session: &ml::Session,
) -> Result<Value> {
    use Tool::*;
    if tool == GetGateReport {
        let report = cache
            .report(args.report_id.as_deref().unwrap())?
            .ok_or_else(Error::stale)?;
        if args
            .snapshot_id
            .as_deref()
            .is_some_and(|id| report["snapshot_id"] != id)
        {
            return Err(Error::stale());
        }
        let mut output = envelope(tool, report["snapshot_id"].as_str(), "HIT");
        output["data"] = report;
        return Ok(output);
    }
    if tool == GetAnalysisCoverage && args.scope.paths.is_none() && args.scope.target.is_none() {
        if let Some(id) = &args.snapshot_id {
            if let Some(coverage) = cache.coverage(id)? {
                let mut output = envelope(tool, Some(id), "HIT");
                output["data"] = coverage;
                return Ok(output);
            }
        }
    }
    if matches!(tool, IndexRepository | UpdateIndex) {
        let head = head.expect("validated revision");
        let (previous, changes) = if let Some(base) = base {
            let previous = cache
                .tagged(&Cache::revision_tag(base, policy), deadline)?
                .ok_or_else(Error::stale)?;
            let frozen = repo.capture(head.into(), deadline, |path| policy.selects(path))?;
            let changes = repo.changes(&previous, &frozen, deadline)?;
            (Some((previous, frozen)), changes)
        } else {
            (None, Vec::new())
        };
        let (previous, frozen) = if let Some((previous, frozen)) = previous {
            (Some(previous), frozen)
        } else {
            let frozen = repo.capture(head.into(), deadline, |path| {
                policy.selects(path)
                    && args.scope.selects(path)
                    && args
                        .scope
                        .target
                        .as_ref()
                        .is_none_or(|target| match target {
                            Target::Chunk(chunk) => chunk.path == path,
                            Target::Function(reference) => reference
                                .function_id
                                .rsplit_once("::")
                                .is_some_and(|(file, _)| file == path),
                        })
            })?;
            (None, frozen)
        };
        if let Some(id) = &args.snapshot_id {
            let selected = cache.read(id, deadline)?.ok_or_else(Error::stale)?;
            if selected.revision != frozen.revision || selected.hashes != frozen.hashes {
                return Err(Error::stale());
            }
        }
        // A whole index with no base to update from still reuses, from the
        // index published last, every file whose hash did not change.
        let donor = match previous {
            Some(_) => None,
            None => cache.latest(deadline)?,
        };
        let publication = cache.publish(
            &frozen,
            policy,
            previous.as_ref(),
            donor.as_ref(),
            &changes,
            &args.scope,
            deadline,
        )?;
        let mut output = envelope(
            tool,
            Some(&publication.id),
            if publication.reused {
                "PARTIAL"
            } else {
                "MISS"
            },
        );
        output["data"] = publication.data;
        if let Some(corpus) = cache.read(&publication.id, deadline)? {
            ml::warm_vectors(&mut output, &corpus, &args.scope, deadline, session);
        }
        return Ok(output);
    }

    // A snapshot that is not indexed itself (a commit made since the index, a
    // policy edited since) is analysed over the index published last: only
    // the files whose hash differs are read again. `None` when the cache
    // holds no index at all, and then a timeout says so.
    let latest = |cache: &Cache| -> Result<Option<Corpus>> {
        let latest = cache.latest(deadline)?;
        deadline.reading(latest.is_some());
        Ok(latest)
    };
    let base_corpus = base
        .map(|base| {
            Ok::<_, Error>(
                match cache.tagged(&Cache::revision_tag(base, policy), deadline)? {
                    Some(corpus) => corpus,
                    None => cache.analyze_with_base(
                        &repo.capture(base.into(), deadline, |path| policy.selects(path))?,
                        policy,
                        latest(cache)?.as_ref(),
                        false,
                        deadline,
                    )?,
                },
            )
        })
        .transpose()?;
    let target_revision = head.unwrap_or(WORKTREE);
    let corpus = if let Some(id) = args
        .snapshot_id
        .as_deref()
        .or(args.left_snapshot_id.as_deref())
    {
        let corpus = cache.read(id, deadline)?.ok_or_else(Error::stale)?;
        if head.is_some() && corpus.revision != target_revision {
            return Err(Error::stale());
        }
        if head.is_some() {
            let current = repo.capture(target_revision.into(), deadline, |path| {
                policy.selects(path)
            })?;
            if current.hashes != corpus.hashes {
                return Err(Error::stale());
            }
        }
        corpus
    } else if target_revision != WORKTREE {
        match cache.tagged(&Cache::revision_tag(target_revision, policy), deadline)? {
            Some(corpus) => corpus,
            None => {
                let donor = match &base_corpus {
                    Some(_) => {
                        deadline.reading(true);
                        None
                    }
                    None => latest(cache)?,
                };
                cache.analyze_with_base(
                    &repo.capture(target_revision.into(), deadline, |path| {
                        policy.selects(path)
                    })?,
                    policy,
                    base_corpus.as_ref().or(donor.as_ref()),
                    false,
                    deadline,
                )?
            }
        }
    } else {
        let frozen = repo.capture(WORKTREE.into(), deadline, |path| policy.selects(path))?;
        if tool == GetAnalysisCoverage {
            match cache.tagged(&Cache::tag(&frozen, policy), deadline)? {
                Some(corpus) => corpus,
                None => Cache::analyze_files(&frozen, false, deadline)?,
            }
        } else {
            // Tools on the working tree have a short deadline. When the tree
            // itself is not indexed, reuse an indexed HEAD, else the index
            // published last: a file whose hash did not change keeps its
            // record, and every captured worktree hash is still checked.
            let indexed_head = if base_corpus.is_none()
                && !cache.has_tag(&Cache::tag(&frozen, policy))?
            {
                match repo
                    .pin("HEAD", deadline)
                    .ok()
                    .map(|revision| cache.tagged(&Cache::revision_tag(&revision, policy), deadline))
                    .transpose()?
                    .flatten()
                {
                    Some(corpus) => {
                        deadline.reading(true);
                        Some(corpus)
                    }
                    None => latest(cache)?,
                }
            } else {
                None
            };
            cache.analyze_with_base(
                &frozen,
                policy,
                base_corpus.as_ref().or(indexed_head.as_ref()),
                tool == CheckDiff,
                deadline,
            )?
        }
    };
    deadline.snapshot(&corpus.id);
    let mut output = envelope(
        tool,
        Some(&corpus.id),
        if corpus.cached { "HIT" } else { "MISS" },
    );
    if let Some(target) = args.scope.target.as_ref() {
        compare::resolve(&corpus, target, deadline)?;
    }

    match tool {
        GetAnalysisCoverage => output["data"] = corpus.coverage(&args.scope),
        CompareChunks | CompareFunctions | ProveEquivalence | CompareResourceCost => {
            let right_corpus = if let Some(id) = &args.right_snapshot_id {
                if corpus.id != *id {
                    Some(cache.read(id, deadline)?.ok_or_else(Error::stale)?)
                } else {
                    None
                }
            } else {
                None
            };
            let left = compare::resolve(&corpus, args.left.as_ref().unwrap(), deadline)?;
            let right = compare::resolve(
                right_corpus.as_ref().unwrap_or(&corpus),
                args.right.as_ref().unwrap(),
                deadline,
            )?;
            output["locations"] = json!([left.location(), right.location()]);
            compare_pair(tool, &left, &right, args, &mut output, deadline, session)?;
        }
        InspectSemanticIr | EstimateResourceCost => {
            let target = compare::resolve(&corpus, args.target.as_ref().unwrap(), deadline)?;
            output["locations"] = json!([target.location()]);
            if tool == InspectSemanticIr {
                output["data"] =
                    compare::inspect(&target, args.normalization.as_deref(), deadline)?;
            } else {
                resource_cost(&target, &corpus, args, &mut output, session);
            }
        }
        FindExistingImplementation => {
            let (query, skip, language) = match args.query.as_ref().unwrap() {
                Query::Snippet(snippet) => (
                    compare::snippet_file(&snippet.source, &snippet.language, deadline)?,
                    None,
                    compare::path_language(&format!(
                        "snippet.{}",
                        polyglot::extension(&snippet.language).unwrap_or("py")
                    )),
                ),
                Query::Target(target) => {
                    let resolved = compare::resolve(&corpus, target, deadline)?;
                    let language = compare::path_language(resolved.path);
                    let mut query = corpus.files[resolved.path].as_ref().clone();
                    query.functions.retain(|f| f.local == resolved.id);
                    let skip = query.functions.first().map(|f| f.id.clone());
                    if resolved.span != resolved.function().span {
                        let source = &resolved.source
                            [resolved.span.start as usize..resolved.span.end as usize];
                        query = compare::snippet_file(source, language, deadline)?;
                    }
                    (query, skip, language)
                }
            };
            let python = language == "python";
            if query.functions.is_empty()
                || (python && query.functions.iter().all(|f| f.fingerprints.is_none()))
                || (!python && query.functions.iter().all(|f| f.signature.is_none()))
            {
                return Err(Error::unsupported(if python {
                    "no analyzable Python function in the query"
                } else {
                    "no analyzable function in the query"
                }));
            }
            let mut candidates = search::lookup(
                &query,
                language,
                &corpus,
                &args.scope,
                skip.as_deref(),
                deadline,
            )?;
            let limit = args.limit.unwrap_or(if skip.is_some() { 10 } else { 3 });
            deadline.check()?;
            // The ML (G3) vector tier is reserved for conforming Python input.
            let g3 = if python {
                ml::g3_candidates(&query, &corpus, &args.scope, limit + 1, deadline, session)
            } else {
                ml::G3Result::unavailable("the G3 vector tier only serves Python queries")
            };
            let mut vector_only = BTreeSet::new();
            let mut vector_led = BTreeSet::new();
            for (entry, score) in g3.hits {
                if skip.as_deref() == Some(entry.function.id.as_str()) {
                    continue;
                }
                if let Some((_, known)) = candidates
                    .iter_mut()
                    .find(|(known, _)| known.function.id == entry.function.id)
                {
                    // A deterministic candidate the vectors rank higher moves up.
                    if score > *known {
                        *known = score;
                        vector_led.insert(entry.function.id.as_str());
                    }
                    continue;
                }
                vector_only.insert(entry.function.id.as_str());
                candidates.push((entry, score));
            }
            search::rank(&mut candidates);
            // An encoder that was not ready in time: an empty list must not
            // read as "nothing like this exists".
            if g3.status["reason"] == ml::STILL_LOADING {
                output["recommendation"] = json!("The code encoder is still loading: this search did not compare by meaning. Ask again in a few seconds before writing a new function.");
            }
            output["data"] = json!({"truncated":candidates.len()>limit,"g3":g3.status});
            output["similar_candidates"] = json!(candidates.iter().take(limit).map(|(entry,score)|{
                let mut candidate = json!({"id":entry.function.id,"location":location(&corpus.id,entry.path,&entry.function.span),"score":score,"name":entry.function.name});
                if vector_only.contains(entry.function.id.as_str()) {
                    candidate["evidence"] = json!("G3_VECTOR");
                } else if vector_led.contains(entry.function.id.as_str()) {
                    candidate["evidence"] = json!("G3_VECTOR+STRUCTURE");
                }
                candidate
            }).collect::<Vec<_>>());
            output["proof_level"] = json!("P1_HEURISTIC");
        }
        FindFactorizableDuplicates => {
            let limit = args.limit.unwrap_or(10);
            let opts = factorizable::Options {
                min_logic_lines: args.min_logic_lines.unwrap_or(8),
                min_branches: args.min_branches.unwrap_or(6),
                include_exact_clones: args.include_exact_clones,
            };
            let mut found = factorizable::find_with_options(
                &corpus,
                &args.scope,
                None,
                limit + 1,
                opts,
                deadline,
            )?;
            let actionable =
                factorizable::actionable_clones(&corpus, &args.scope, limit, deadline)?;
            if args.include_exact_clones {
                let mut seen: BTreeSet<String> = found
                    .iter()
                    .filter_map(|v| v["fingerprint"].as_str().map(str::to_owned))
                    .collect();
                for item in &actionable {
                    if found.len() > limit {
                        break;
                    }
                    if item["proof_level"] != "P4_DEMONSTRATED" {
                        continue;
                    }
                    let fp = item["fingerprint"].as_str().unwrap_or("");
                    if seen.insert(fp.to_owned()) {
                        found.push(item.clone());
                    }
                }
            }
            let truncated = found.len() > limit;
            found.truncate(limit);
            if !found.is_empty()
                || actionable
                    .iter()
                    .any(|item| item["proof_level"] == "P4_DEMONSTRATED")
            {
                output["proof_level"] = json!("P4_DEMONSTRATED");
            } else if !actionable.is_empty() {
                output["proof_level"] = json!("P1_HEURISTIC");
            }
            let mut data = json!({
                "findings": found,
                "truncated": truncated,
            });
            if !actionable.is_empty() || args.include_exact_clones {
                data["actionable_clones"] = json!(actionable);
            }
            output["data"] = data;
        }
        FindDuplicates => {
            let mut found = search::duplicates(
                cache,
                &corpus,
                &args.scope,
                args.intra_function_only,
                None,
                deadline,
            )?;
            // Suppress tiny stubs and fragments in discovery only. Keep the
            // complete evidence for explicit comparisons and regression gates.
            if !args.intra_function_only {
                found.found.retain(search::Duplicate::substantial);
            }
            let limit = args.limit.unwrap_or(10);
            search::sort_by_impact(&mut found.found, &corpus);
            #[cfg(feature = "ml")]
            if ml::model_dir_from_env().is_some() {
                search::rerank_local(&mut found.found, &corpus, deadline, session);
            }
            let findings = found
                .found
                .iter()
                .take(limit)
                .map(|pair| {
                    search::duplicate_finding(
                        pair,
                        &corpus,
                        Class::Historical,
                        policy,
                        false,
                        deadline,
                    )
                    .map(|(value, _)| value)
                })
                .collect::<Result<Vec<_>>>()?;
            output["data"] =
                json!({"findings":findings,"truncated":found.truncated || found.found.len()>limit});
            output["proof_level"] = json!("P1_HEURISTIC");
            if !args.intra_function_only {
                ml::enrich_duplicates(&mut output, &corpus, &args.scope, limit, deadline, session);
            }
            if found.truncated {
                finish(
                    &mut output,
                    "UNKNOWN",
                    "SEARCH_BUDGET",
                    "The structural search reached its logical budget.",
                );
            }
        }
        ScanRepo | CheckDiff | GetDuplicationMetrics => {
            let diff = if let Some(base_corpus) = &base_corpus {
                let changes = repo.changes(base_corpus, &corpus, deadline)?;
                Some(Diff::new(base_corpus, &corpus, &changes, deadline)?)
            } else {
                None
            };
            analyze_repo(
                cache,
                policy,
                tool,
                &corpus,
                base_corpus.as_ref().zip(diff.as_ref()),
                &mut output,
                args,
                deadline,
                session,
            )?;
        }
        IndexRepository | UpdateIndex | GetGateReport => unreachable!(),
    }
    Ok(output)
}

fn compare_pair(
    tool: Tool,
    left: &compare::Resolved<'_>,
    right: &compare::Resolved<'_>,
    args: &Args,
    out: &mut Value,
    deadline: &Deadline,
    session: &ml::Session,
) -> Result<()> {
    use Tool::*;
    if tool == CompareResourceCost {
        let l = compare::cost_report(left, &args.size_bounds);
        deadline.check()?;
        let r = compare::cost_report(right, &args.size_bounds);
        let l = l
            .function(left.id)
            .ok_or_else(|| Error::unsupported("left function cost is unavailable"))?;
        let r = r
            .function(right.id)
            .ok_or_else(|| Error::unsupported("right function cost is unavailable"))?;
        let cost = |f: &sci_cost::FunctionCostSummary| json!({"cpu":compare::summarize_cost(&f.cpu),"ram_peak_extra":compare::summarize_cost(&f.peak_extra_bytes)});
        let complete = left.span == left.function().span && right.span == right.function().span;
        out["data"] = json!({"left":cost(l),"right":cost(r),
                "cpu_delta":if complete {compare::cost_delta(&l.cpu,&r.cpu)} else {"unknown"},
                "ram_delta":if complete {compare::cost_delta(&l.peak_extra_bytes,&r.peak_extra_bytes)} else {"unknown"}});
        if args.cost_v3 {
            out["data"]["cost_v3"] = compare::compare_v3(left, right);
        }
        if !complete {
            out["assumptions"] =
                json!(["The reported upper bounds are for the enclosing function invocations."]);
        }
        out["proof_level"] = json!("P1_HEURISTIC");
        return Ok(());
    }

    let proof = compare::proof_with_domain(left, right, &args.domain, deadline)?;
    match tool {
        CompareChunks => {
            deadline.check()?;
            let cmp = compare::blast(left, right)?;
            out["data"] = compare::comparison(&cmp, left, right);
            out["factorizability_score"] = json!(cmp
                .factorization
                .as_ref()
                .and_then(|f| f.factorizability_score));
            out["data"]["semantic_status"] = match &proof {
                ProofResult::Equal(_) => {
                    out["is_duplicate"] = json!(true);
                    json!("PROVEN_EQUIVALENT")
                }
                ProofResult::Different(_) => {
                    out["is_duplicate"] = json!(false);
                    finish(
                        out,
                        "WARN",
                        "COUNTEREXAMPLE",
                        "A closed integer return distinguishes the functions.",
                    );
                    json!("PROVEN_DIFFERENT")
                }
                ProofResult::Unknown(_) => {
                    if cmp.class.is_some() {
                        out["proof_level"] = json!("P1_HEURISTIC");
                    }
                    finish(
                        out,
                        "UNKNOWN",
                        "INSUFFICIENT_INFO",
                        "No applicable deterministic proof or calibrated duplicate score.",
                    );
                    json!("INSUFFICIENT_INFO")
                }
            };
            ml::enrich_compare_chunks(
                out,
                left,
                right,
                &cmp,
                matches!(&proof, ProofResult::Unknown(_)),
                session,
            );
        }
        CompareFunctions => {
            let l = left.function();
            let r = right.function();
            let difference = |changed: bool, description: &str| {
                if changed {
                    vec![description.to_owned()]
                } else {
                    Vec::new()
                }
            };
            let effects = |function: &sci_ir::FunctionIr| {
                function
                    .blocks
                    .iter()
                    .flat_map(|b| &b.insts)
                    .fold((0, 0), |(must, may), inst| {
                        (must | inst.effects.must, may | inst.effects.may)
                    })
            };
            let flow = |function: &sci_ir::FunctionIr| {
                digest(
                    &function
                        .cfg
                        .iter()
                        .map(|edge| (edge.from, edge.to, edge.kind))
                        .collect::<Vec<_>>(),
                )
            };
            out["data"] = json!({
                "signature_changes":difference(l.params.len() != r.params.len(),"Parameter count changed."),
                "effects_delta":difference(effects(l) != effects(r),"Observed effect masks changed."),
                "control_flow_delta":difference(flow(l) != flow(r),"Control-flow edges changed."),
                "relation":proof.relation(),
            });
            if proof.relation() == "unknown" {
                finish(
                    out,
                    "UNKNOWN",
                    "INSUFFICIENT_INFO",
                    "Semantic equivalence is unresolved.",
                );
            }
        }
        ProveEquivalence => {
            out["assumptions"] = proof
                .assumptions()
                .map(|assumptions| json!(assumptions))
                .unwrap_or_else(|| json!(args.domain));
            out["data"] = json!({"relation":proof.relation(),"proof_artifact":null,
                "backend":proof.backend()});
            if proof.relation() == "unknown" {
                finish(
                    out,
                    "UNKNOWN",
                    "UNSUPPORTED",
                    "The deterministic proof subset does not cover this obligation.",
                );
            }
        }
        _ => unreachable!(),
    }
    compare::proof_details(out, &proof, tool == ProveEquivalence);
    Ok(())
}

fn resource_cost(
    target: &compare::Resolved<'_>,
    corpus: &Corpus,
    args: &Args,
    out: &mut Value,
    session: &ml::Session,
) {
    use sci_cost::{CostBound, CostUnit};
    let report = compare::cost_report(target, &args.size_bounds);
    let scoped = target.span == target.function().span;
    let summary = report.function(target.id);
    let mut cpu = summary
        .map(|f| f.cpu.clone())
        .unwrap_or_else(|| CostBound::unknown(CostUnit::Operations, "fragment boundary"));
    let mut ram = summary
        .map(|f| f.peak_extra_bytes.clone())
        .unwrap_or_else(|| CostBound::unknown(CostUnit::Bytes, "fragment boundary"));
    if !scoped {
        cpu.lower = None;
        ram.lower = None;
        out["assumptions"] =
            json!(["The reported upper bounds are for the enclosing function invocation."]);
    }
    let default_rule = policy::Rule::default();
    let hotspots: Vec<_> = corpus.files[target.path]
        .hotspots
        .iter()
        .filter(|hit| hit.span.intersects(&(&target.span).into()))
        .take(args.limit.unwrap_or(SUMMARY_LIMIT))
        .map(|hit| {
            search::cost_finding(
                hit,
                target.path,
                corpus,
                Class::Unclassified,
                &default_rule,
                false,
            )
        })
        .collect();
    out["data"] = json!({"cpu":compare::summarize_cost(&cpu),"ram_peak_extra":compare::summarize_cost(&ram),"hotspots":hotspots,
        "unknown_reasons":summary.map(|f|&f.unknown_reasons)});
    ml::enrich_resource_cost(out, target.function(), target.source, &report, session);
    if args.cost_v3 {
        out["data"]["cost_v3"] = compare::snapshot_cost(target).0;
    }
    if summary.is_none() {
        finish(
            out,
            "UNKNOWN",
            "UNSUPPORTED",
            "Cost bounds for this fragment boundary are unavailable.",
        );
    } else {
        out["proof_level"] = json!("P1_HEURISTIC");
    }
}

#[allow(clippy::too_many_arguments)]
fn analyze_repo(
    cache: &Cache,
    policy: &Policy,
    tool: Tool,
    corpus: &Corpus,
    base: Option<(&Corpus, &Diff)>,
    out: &mut Value,
    args: &Args,
    deadline: &Deadline,
    session: &ml::Session,
) -> Result<()> {
    let gate = tool == Tool::CheckDiff;
    let changed = base.filter(|_| gate).map(|(old, diff)| {
        // Compare whole-function candidates against the entire index, but
        // only seed advisory alignments with a changed function. A layout
        // edit preserving every normalized tier adds no new clone.
        let mut ids = BTreeSet::new();
        for path in diff.changed.keys() {
            let Some(file) = corpus.files.get(path) else {
                continue;
            };
            for f in &file.functions {
                if !diff.touched(path, &f.span) {
                    continue;
                }
                let prior = diff.previous_id(&f.id);
                if old.files.get(path).is_some_and(|before| {
                    before.functions.iter().any(|g| {
                        if g.id != prior || g.shape != f.shape || g.fingerprints != f.fingerprints {
                            return false;
                        }
                        if f.fingerprints.is_some() {
                            return true;
                        }
                        let Some(language) = polyglot::language_of(path) else {
                            return false;
                        };
                        let tokens = |record: &index::FileRecord, span: &index::Interval| {
                            polyglot::canonical_tokens(
                                record
                                    .source
                                    .as_ref()?
                                    .get(span.0 as usize..span.1 as usize)?,
                                language,
                            )
                        };
                        tokens(file, &f.span)
                            .is_some_and(|new| Some(new) == tokens(before, &g.span))
                    })
                }) {
                    continue;
                }
                ids.insert(prior);
                ids.insert(f.id.clone());
            }
        }
        ids
    });
    let search = search::duplicates(
        cache,
        corpus,
        &args.scope,
        false,
        changed.as_ref(),
        deadline,
    )?;
    let base_search = base
        .map(|(base, _)| {
            let mut search =
                search::duplicates(cache, base, &args.scope, false, changed.as_ref(), deadline)?;
            search.truncated |= base.out_of_coverage(&args.scope);
            Ok::<_, Error>(search)
        })
        .transpose()?;
    let mut classified = search::classify(
        &search,
        base_search.as_ref().zip(base.map(|(_, diff)| diff)),
    );
    // Rank duplicate pairs by impact (exactness -> cheap line/byte count first,
    // then refine the top 256 with exact metrics).
    {
        let mut order: Vec<(usize, (u8, usize, u64))> = classified
            .iter()
            .enumerate()
            .map(|(i, (pair, _))| (i, pair.cheap_rank_key(corpus)))
            .collect();
        order.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let snapshot = classified.clone();
        for (slot, (orig_idx, _)) in classified.iter_mut().zip(order) {
            *slot = snapshot[orig_idx];
        }
        let head_len = classified.len().min(256);
        let mut head_order: Vec<(usize, u8, usize, u32)> = classified[..head_len]
            .iter()
            .enumerate()
            .map(|(i, (pair, _))| {
                let (sim, _, saved) = pair.metrics(corpus);
                (i, pair.tier(), saved, (sim * 100.0) as u32)
            })
            .collect();
        head_order.sort_by(|a, b| {
            (b.1, b.2, b.3)
                .cmp(&(a.1, a.2, a.3))
                .then_with(|| a.0.cmp(&b.0))
        });
        let head_snap = classified[..head_len].to_vec();
        for (slot, (orig_idx, _, _, _)) in classified[..head_len].iter_mut().zip(head_order) {
            *slot = head_snap[orig_idx];
        }
    }
    let incomplete = search.truncated
        || base_search.as_ref().is_some_and(|old| old.truncated)
        || corpus.out_of_coverage(&args.scope);
    if tool == Tool::GetDuplicationMetrics {
        out["data"] = search::metrics(corpus, &args.scope, &classified, base.map(|(_, diff)| diff));
        out["proof_level"] = json!("P1_HEURISTIC");
        if incomplete {
            finish(
                out,
                "UNKNOWN",
                "INCOMPLETE_COVERAGE",
                "Some files or structural alignments could not be analyzed.",
            );
        }
        return Ok(());
    }

    let summary_limit = args.limit.unwrap_or(SUMMARY_LIMIT);
    let mut refactoring: Vec<(f64, usize, Value)> = Vec::new();
    let mut optimization: Vec<(f64, Value)> = Vec::new();
    let mut findings = BTreeMap::<_, Vec<Value>>::new();
    let mut total_historical_count = 0usize;
    let mut total_refactoring_count = 0usize;
    let mut exemptions = BTreeSet::new();
    let mut fail = false;
    let mut demonstrated = BTreeSet::new();
    // A policy edited since the base revision is a warning of its own: the
    // check still applies the rules of the base.
    let policy_changed = policy
        .head_digest
        .as_ref()
        .is_some_and(|head| head != &policy.digest);
    let mut observed = false;
    if let Some((old, diff)) =
        base.filter(|_| gate && !incomplete && policy.config.rules.duplicate_regression.enabled)
    {
        let dup_rule = &policy.config.rules.duplicate_regression;
        let opts = factorizable::Options {
            min_logic_lines: dup_rule.min_logic_lines,
            min_branches: dup_rule.min_branches,
            include_exact_clones: false,
        };
        for mut certified in factorizable::find_with_options(
            corpus,
            &args.scope,
            Some((old, diff)),
            usize::MAX,
            opts,
            deadline,
        )? {
            let exempt = ["left", "right"].iter().find_map(|side| {
                policy.exempt(
                    "duplicate_regression",
                    certified["fingerprint"].as_str()?,
                    certified[*side]["path"].as_str()?,
                    deadline.today(),
                )
            });
            if let Some(id) = exempt {
                exemptions.insert(id.to_owned());
            }
            fail |= exempt.is_none();
            certified["verdict"] = json!(if exempt.is_none() { "FAIL" } else { "PASS" });
            certified["id"] = certified["fingerprint"].clone();
            let key = ["left", "right"].map(|side| {
                (
                    certified[side]["path"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    certified[side]["start_byte"].as_u64().unwrap_or_default(),
                )
            });
            demonstrated.insert(key);
            certified["locations"] = json!([certified["left"], certified["right"]]);
            certified["classification"] = json!("regression");
            certified["reason"] = json!("VERIFIED_HELPER");
            certified["assumptions"] = json!([]);
            certified["rule_id"] = json!("duplicate_regression");
            findings.entry("regression").or_default().push(certified);
        }
    }
    for (pair, class) in classified {
        deadline.check()?;
        if class == Class::Regression
            && !demonstrated.is_empty()
            && demonstrated.contains(
                &pair
                    .entries()
                    .map(|e| (e.path.to_owned(), e.function.span.0)),
            )
        {
            // The verified whole-function finding already includes both sites.
            continue;
        }
        total_refactoring_count += 1;
        if class == Class::Historical {
            total_historical_count += 1;
            if findings
                .get("historical")
                .is_some_and(|list| list.len() >= summary_limit)
            {
                continue;
            }
        }
        let (finding, exemption) =
            search::duplicate_finding(pair, corpus, class, policy, gate, deadline)?;
        exemptions.extend(exemption);
        fail |= finding["verdict"] == "FAIL";
        observed |= finding["verdict"] == "WARN";
        let score = finding["factorizability_score"].as_f64().unwrap_or(0.7);
        let saved = finding["lines_saved"].as_u64().unwrap_or(0) as usize;
        refactoring.push((score, saved, search::hotspot(&finding, score)));
        findings.entry(class.name()).or_default().push(finding);
    }

    // Repo-wide direct & interprocedural DB/HTTP N+1 findings (cost_v3 + sci-sql).
    let head_io = cost_v3::repo_io_findings(corpus, &args.scope);
    let mut head_io_by_path: BTreeMap<String, Vec<index::CostFinding>> = BTreeMap::new();
    for (p, hit) in head_io {
        if gate && base.is_some_and(|(_, diff)| !diff.changed.contains_key(&p)) {
            continue;
        }
        head_io_by_path.entry(p).or_default().push(hit);
    }
    let base_io_keys: BTreeSet<(String, String, String, Option<String>)> =
        if !head_io_by_path.is_empty() {
            base.map(|(old, _)| {
                cost_v3::repo_io_findings(old, &args.scope)
                    .into_iter()
                    .map(|(p, h)| (p, h.rule, h.name, h.label))
                    .collect()
            })
            .unwrap_or_default()
        } else {
            BTreeSet::new()
        };

    for (path, file) in corpus.scoped(&args.scope) {
        deadline.check()?;
        if gate && base.is_some_and(|(_, diff)| !diff.changed.contains_key(path)) {
            continue;
        }
        let regressions = base
            .map(|(base, diff)| diff.cost_changes(base, path, file, &args.scope))
            .unwrap_or_default();
        let io_hits = head_io_by_path.get(path).map(Vec::as_slice).unwrap_or(&[]);
        let io_classified = io_hits.iter().map(|hit| {
            let class = if let Some((old, diff)) = base {
                let prev = diff
                    .previous_id(&format!("{path}::{}", hit.name))
                    .rsplit_once("::")
                    .map(|(p, _)| p.to_owned())
                    .unwrap_or_else(|| path.to_owned());
                if base_io_keys.contains(&(
                    prev.clone(),
                    hit.rule.clone(),
                    hit.name.clone(),
                    hit.label.clone(),
                )) {
                    Class::Historical
                } else if diff.touched(path, &hit.span)
                    && !old.files.get(&prev).is_some_and(|f| !f.parsed)
                {
                    Class::Regression
                } else {
                    Class::Unclassified
                }
            } else {
                Class::Historical
            };
            (hit, class)
        });
        let cost_findings = file
            .hotspots
            .iter()
            .map(|hit| (hit, search::cost_class(hit, path, base)))
            .chain(regressions.iter().map(|hit| (hit, Class::Regression)))
            .chain(io_classified);
        for (hit, class) in cost_findings {
            let rule = &policy.config.rules.resource_regression;
            let mut finding = search::cost_finding(hit, path, corpus, class, rule, gate);
            let fingerprint = finding_fingerprint(&(
                "resource_regression",
                &hit.rule,
                &hit.name,
                &hit.before,
                &hit.after,
            ));
            finding["fingerprint"] = json!(fingerprint[0]);
            if gate && rule.enabled && class == Class::Regression {
                if let Some(id) = fingerprint
                    .iter()
                    .find_map(|f| policy.exempt("resource_regression", f, path, deadline.today()))
                {
                    exemptions.insert(id.into());
                    finding["verdict"] = json!("PASS");
                }
            }
            fail |= finding["verdict"] == "FAIL";
            observed |= finding["verdict"] == "WARN";
            let sev = if hit.severity > 0.0 {
                hit.severity
            } else {
                0.5
            };
            optimization.push((sev, search::hotspot(&finding, sev)));
            if class == Class::Historical {
                total_historical_count += 1;
            }
            let list = findings.entry(class.name()).or_default();
            if class != Class::Historical || list.len() < summary_limit {
                list.push(finding);
            }
        }
    }
    refactoring.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    optimization.sort_by(|a, b| b.0.total_cmp(&a.0));
    let total_optimization_count = optimization.len();
    refactoring.truncate(summary_limit);
    optimization.truncate(summary_limit);
    let refactoring: Vec<Value> = refactoring.into_iter().map(|(_, _, v)| v).collect();
    let optimization: Vec<Value> = optimization.into_iter().map(|(_, v)| v).collect();

    let historical = findings.remove("historical").unwrap_or_default();
    let regressions = findings.remove("regression").unwrap_or_default();
    let unclassified = findings.remove("unclassified").unwrap_or_default();

    if gate {
        let base = base.unwrap().0;
        let mut report = json!({"base":base.revision,"head":corpus.revision,"snapshot_id":corpus.id,
            "policy_digest":policy.digest,"head_policy_digest":policy.head_digest,
            "policy_changed": policy_changed,
            "gates":regressions,"historical_debt":historical,"unclassified":unclassified,"complete":!incomplete,
            "exemptions_applied":exemptions});
        let id = digest(&("sci/gate/1", &report));
        report["report_id"] = json!(id);
        cache.save_report(&id, &report, deadline)?;
        out["data"] = report;
    } else {
        let returned_historical_count = historical.len();
        let returned_refactoring_count = refactoring.len();
        let returned_optimization_count = optimization.len();
        let total_count = total_historical_count;
        let returned_count = returned_historical_count;
        out["data"] = json!({
            "historical_debt": historical,
            "diff_regressions": regressions,
            "unclassified": unclassified,
            "total_historical_count": total_historical_count,
            "returned_historical_count": returned_historical_count,
            "historical_truncated": total_historical_count > returned_historical_count,
            "total_refactoring_count": total_refactoring_count,
            "returned_refactoring_count": returned_refactoring_count,
            "refactoring_truncated": total_refactoring_count > returned_refactoring_count,
            "total_optimization_count": total_optimization_count,
            "returned_optimization_count": returned_optimization_count,
            "optimization_truncated": total_optimization_count > returned_optimization_count,
            "total_count": total_count,
            "returned_count": returned_count,
            "truncated": total_count > returned_count
                || total_refactoring_count > returned_refactoring_count
                || total_optimization_count > returned_optimization_count,
        });
        out["refactoring_hotspots"] = json!(refactoring);
        out["optimization_hotspots"] = json!(optimization);
        if tool == Tool::ScanRepo {
            ml::enrich_scan_repo(
                out,
                corpus,
                &args.scope,
                args.limit.unwrap_or(SUMMARY_LIMIT),
                deadline,
                session,
            );
        }
    }
    if let Some((_, diff)) = base.filter(|_| gate) {
        // Advisory only: the gate verdict below never reads it.
        ml::enrich_diff(
            out,
            corpus,
            &args.scope,
            &|entry: &search::Entry<'_>| diff.touched(entry.path, &entry.function.span),
            args.limit.unwrap_or(SUMMARY_LIMIT),
            deadline,
            session,
        );
    }
    out["proof_level"] = json!(if fail
        && out["data"]["gates"].as_array().is_some_and(|gates| gates
            .iter()
            .any(|gate| gate["verdict"] == "FAIL" && gate["proof_level"] == "P4_DEMONSTRATED"))
    {
        "P4_DEMONSTRATED"
    } else {
        "P1_HEURISTIC"
    });
    if fail {
        finish(
            out,
            "FAIL",
            "REGRESSION",
            "A regression violated the repository policy.",
        );
    } else if incomplete {
        finish(
            out,
            "UNKNOWN",
            "INCOMPLETE_COVERAGE",
            "Some files or structural alignments could not be analyzed.",
        );
    } else if observed {
        finish(
            out,
            "WARN",
            "OBSERVATIONS",
            "The analysis found changes to review.",
        );
    } else if policy_changed {
        // No finding: say what the warning is about.
        finish(out, "WARN", "OBSERVATIONS", POLICY_CHANGED);
        if out["recommendation"].is_null() {
            out["recommendation"] = json!(COMMIT_POLICY);
        }
    }
    Ok(())
}

pub(crate) fn digest(value: &impl Serialize) -> String {
    sci_store::content_digest(&serde_json::to_vec(value).expect("serializable analysis data"))
}

pub(crate) fn finding_fingerprint(value: &impl Serialize) -> [String; 2] {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(value).expect("serializable finding data");
    [
        format!("sha256:{:x}", Sha256::digest(&bytes)),
        format!("blake3:{}", sci_store::content_digest(&bytes)),
    ]
}

pub(crate) fn location(snapshot: &str, path: &str, span: &Interval) -> Value {
    json!({"snapshot_id":snapshot,"path":path,"start_byte":span.0,"end_byte":span.1})
}

fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn finish(value: &mut Value, verdict: &str, code: &str, message: &str) {
    value["verdict"] = json!(verdict);
    value["reason"] = json!({"code":code,"message":message});
}

fn envelope(tool: Tool, snapshot: Option<&str>, cache: &str) -> Value {
    let mut output = json!({
        "schema_version":"1.0","tool":tool.name(),"snapshot_id":snapshot,"verdict":"PASS","proof_level":"P0_UNKNOWN",
        "reason":{"code":"OK","message":"Analysis completed."},"locations":[],"assumptions":[],"similar_candidates":[],
        "counterexamples":[],"execution_time_ms":0,"cache_state":cache,"recommendation":null,
        "analyzer_versions":{"frontend":"py1","ir":sci_ir::SCHEMA_VERSION.to_string(),"normalizer":sci_norm::NORM_VERSION.to_string(),
            "blast":sci_blast::BLAST_VERSION.to_string(),"cost":sci_cost::COST_CATALOG_VERSION,"policy":"1"},
        "data":{},
    });
    if tool == Tool::CompareChunks {
        output["similarity_pct"] = Value::Null;
        output["is_duplicate"] = Value::Null;
        output["factorizability_score"] = Value::Null;
    }
    if tool == Tool::ScanRepo {
        output["refactoring_hotspots"] = json!([]);
        output["optimization_hotspots"] = json!([]);
    }
    output
}
