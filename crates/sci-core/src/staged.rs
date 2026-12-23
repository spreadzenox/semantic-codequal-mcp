//! `check_staged`: gate the frozen Git index against `HEAD`.
//!
//! The staged content is captured from Git objects only (`git ls-files
//! --stage -z` then `git cat-file --batch`), as the [`INDEX`] pseudo-revision,
//! and analyzed by the same pipeline as `check_diff` (`Cache`, `Diff`,
//! `analyze_repo`, `factorizable`). Unstaged edits and untracked files are
//! never read, Git runs with `GIT_OPTIONAL_LOCKS=0` and no command writes the
//! index or the working tree. The trusted policy is `HEAD`'s `.sci-gate.toml`;
//! a staged or working-tree policy edit can never weaken it (a staged edit is
//! only reported through `policy_changed`, which yields `WARN`).
//!
//! Response: the `check_diff` envelope with `tool = "check_staged"`. `data`
//! always carries
//! - `base`: the `HEAD` commit, or `null` on an unborn branch;
//! - `head`: `"INDEX"`;
//! - `unborn_head`: whether `HEAD` has no commit yet;
//! - `complete`: whether every analyzable staged path was analyzed;
//! - `report_id` (`null` when no gate report was produced), `gates`,
//!   `historical_debt`, `unclassified`;
//! - `staged_changes`: `[{status, path, old_path, gitlink}]` from
//!   `git diff --cached --raw -z --find-renames` (`old_path` for renames);
//! - `skipped_gitlinks`: staged submodule entries, never lowered.
//!
//! Outcomes (`reason.code`):
//! - `NO_BASE_COMMIT`: unborn `HEAD`, `PASS`, never blocking;
//! - `NO_STAGED_CHANGES` / `NO_ANALYZABLE_CHANGES`: fast `PASS` without
//!   analysis when nothing (or only gitlinks and unselected paths) is staged;
//! - `UNMERGED_INDEX`: unresolved conflicts, `UNKNOWN`, `complete: false`;
//! - otherwise the `check_diff` verdicts. Only `FAIL` under an `enforce`
//!   trusted policy blocks; `UNKNOWN` (incomplete, timeout) never blocks.

use crate::contract::Args;
use crate::index::Cache;
use crate::policy::{Policy, POLICY_FILE};
use crate::search::Diff;
use crate::snapshot::{cache_dir, Repo, StagedChange, INDEX};
use crate::Tool;
use crate::{analyze_repo, bypass, elapsed, envelope, finish, Deadline, Error, Response, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

pub(crate) const TOOL_NAME: &str = "check_staged";
const DEFAULT_POLICY: &[u8] = b"sci/default-policy/1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

/// Validate `{"repo"?: string, "timeout_ms"?: integer >= 1}`.
pub(crate) fn decode(input: Value) -> Result<Args> {
    let fields = input
        .as_object()
        .ok_or_else(|| Error::invalid("check_staged input must be a JSON object"))?;
    for (name, value) in fields {
        if !matches!(name.as_str(), "repo" | "timeout_ms")
            || value.is_null()
            || value.as_str() == Some("")
        {
            return Err(Error::invalid(format!("invalid parameter {name}")));
        }
    }
    let input: Input = serde_json::from_value(input)
        .map_err(|error| Error::invalid(format!("invalid check_staged input: {error}")))?;
    if input.timeout_ms == Some(0) {
        return Err(Error::invalid("timeout_ms must be at least 1"));
    }
    Ok(Args {
        repo: input.repo.unwrap_or_else(|| ".".into()),
        timeout_ms: input.timeout_ms,
        ..Args::default()
    })
}

pub(crate) fn run(root: &Path, args: &Args, deadline: &Deadline) -> Result<Response> {
    let repo = Repo::open(root)?;
    let dir = repo.git_dir(deadline)?;
    let base = repo.head_commit(deadline)?;
    let changes = repo.staged_changes(base.as_deref(), deadline)?;
    let summary = |output: &mut Value, unborn: bool| {
        output["data"]["base"] = json!(base);
        output["data"]["head"] = json!(INDEX);
        output["data"]["unborn_head"] = json!(unborn);
        output["data"]["staged_changes"] = json!(changes);
        output["data"]["skipped_gitlinks"] = json!(changes
            .iter()
            .filter(|change| change.gitlink)
            .map(|change| &change.path)
            .collect::<Vec<_>>());
    };
    let done = |mut output: Value, blocking: bool| {
        output["tool"] = json!(TOOL_NAME);
        output["execution_time_ms"] = json!(elapsed(deadline.start));
        Ok(Response {
            json: output,
            blocking,
        })
    };

    let Some(base) = base.clone() else {
        let mut output = quick(
            "NO_BASE_COMMIT",
            "HEAD has no commit yet: the staged files have no trusted base to compare against.",
        );
        output["recommendation"] =
            json!("Create the initial commit; later commits are gated against it.");
        summary(&mut output, true);
        return done(output, false);
    };
    if changes.iter().any(|change| change.status == 'U') {
        let message = "The Git index has unmerged entries; resolve the conflicts first.";
        let mut output = quick("UNMERGED_INDEX", message);
        finish(&mut output, "UNKNOWN", "UNMERGED_INDEX", message);
        output["data"]["complete"] = json!(false);
        summary(&mut output, false);
        return done(output, false);
    }

    // Trusted policy: always the base commit's, never the staged or worktree file.
    let mut policy = Policy::load(repo.policy_bytes(&base, deadline)?.as_deref())?;
    deadline.policy(
        &policy,
        Tool::CheckDiff,
        crate::ml::Session::deep(args.depth, policy.config.max_depth),
    );
    deadline.check()?;
    let staged_policy = repo.index_policy_bytes(deadline)?;
    policy.head_digest = Some(sci_store::content_digest(
        staged_policy.as_deref().unwrap_or(DEFAULT_POLICY),
    ));
    let analyzable = |change: &StagedChange| {
        !change.gitlink
            && std::iter::once(&change.path)
                .chain(&change.old_path)
                .any(|path| path == POLICY_FILE || policy.selects(path))
    };
    if !changes.iter().any(analyzable) {
        let mut output = if changes.is_empty() {
            quick("NO_STAGED_CHANGES", "Nothing is staged.")
        } else {
            quick(
                "NO_ANALYZABLE_CHANGES",
                "No staged path is selected by the trusted policy.",
            )
        };
        output["data"]["policy_digest"] = json!(policy.digest);
        output["data"]["head_policy_digest"] = json!(policy.head_digest);
        output["data"]["policy_changed"] = json!(false);
        summary(&mut output, false);
        return done(output, false);
    }

    let cache_path = cache_dir(&dir)?;
    let mut cache = Cache::open(&cache_path)?;
    let session = crate::ml::Session::new(args.depth, policy.config.max_depth, Some(&cache_path));
    let result = analyze(&repo, &mut cache, &policy, &base, args, deadline, &session);
    let mut output = bypass(Tool::CheckDiff, result, deadline)?;
    deadline.check()?;
    if output["verdict"] == "UNKNOWN" {
        output["data"]["complete"] = json!(false);
    }
    for key in ["report_id", "gates", "historical_debt", "unclassified"] {
        if output["data"].get(key).is_none() {
            output["data"][key] = if key == "report_id" {
                Value::Null
            } else {
                json!([])
            };
        }
    }
    summary(&mut output, false);
    // Matches `check_diff`: only the trusted policy decides, and an
    // incomplete (`UNKNOWN`) gate never blocks.
    let blocking = output["verdict"] != "UNKNOWN"
        && policy.blocking(output["verdict"].as_str().unwrap_or("UNKNOWN"));
    done(output, blocking)
}

fn analyze(
    repo: &Repo,
    cache: &mut Cache,
    policy: &Policy,
    base: &str,
    args: &Args,
    deadline: &Deadline,
    session: &crate::ml::Session,
) -> Result<Value> {
    let base_corpus = match cache.tagged(&Cache::revision_tag(base, policy), deadline)? {
        Some(corpus) => corpus,
        // `HEAD` moves with every commit: analyse it over the index
        // published last, reading only the files that differ.
        None => {
            let latest = cache.latest(deadline)?;
            deadline.reading(latest.is_some());
            cache.analyze_with_base(
                &repo.capture(base.into(), deadline, |path| policy.selects(path))?,
                policy,
                latest.as_ref(),
                false,
                deadline,
            )?
        }
    };
    let frozen = repo.capture_index(deadline, |path| policy.selects(path))?;
    let corpus = cache.analyze_with_base(&frozen, policy, Some(&base_corpus), true, deadline)?;
    deadline.snapshot(&corpus.id);
    let mut output = envelope(
        Tool::CheckDiff,
        Some(&corpus.id),
        if corpus.cached { "HIT" } else { "MISS" },
    );
    let changes = repo.changes(&base_corpus, &corpus, deadline)?;
    let diff = Diff::new(&base_corpus, &corpus, &changes, deadline)?;
    analyze_repo(
        cache,
        policy,
        Tool::CheckDiff,
        &corpus,
        Some((&base_corpus, &diff)),
        &mut output,
        args,
        deadline,
        session,
    )?;
    Ok(output)
}

/// A complete, non-blocking response that needed no analysis.
fn quick(code: &str, message: &str) -> Value {
    let mut output = envelope(Tool::CheckDiff, None, "BYPASSED");
    output["tool"] = json!(TOOL_NAME);
    finish(&mut output, "PASS", code, message);
    output["data"] = json!({"report_id":null,"gates":[],"historical_debt":[],"unclassified":[],
        "complete":true});
    output
}
