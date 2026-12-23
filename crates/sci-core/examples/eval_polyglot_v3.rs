//! V3-3 polyglot gate runner: emits prediction files for the sealed
//! `bench/v3_polyglot/eval_polyglot.py` scorer.
//!
//! ```text
//! eval_polyglot_v3 cross-lang <negatives.jsonl.gz> <positives.jsonl.gz> <out.jsonl> [threads]
//! eval_polyglot_v3 retrieval  <retrieval_queries.jsonl.gz> <repos_dir> <out.jsonl>
//! eval_polyglot_v3 p58p59     <p58_p59_manifest.json> <repos_dir> <out.jsonl>
//! ```
//!
//! Only what a real client would hold is read from the bench: pair sources
//! and languages, query drafts and their language, and diffs. Families,
//! template ids, witnesses, targets, expected labels and outcomes are never
//! consulted before the sealed scorer runs. Every pair, query and diff goes
//! through the same domain options and the same engine entry point.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn jsonl(path: &str) -> Result<Vec<Value>> {
    let reader: Box<dyn BufRead> = if path.ends_with(".gz") {
        let child = Command::new("gzip")
            .args(["-dc", path])
            .stdout(Stdio::piped())
            .spawn()?;
        Box::new(BufReader::new(child.stdout.expect("piped stdout")))
    } else {
        Box::new(BufReader::new(std::fs::File::open(path)?))
    };
    let mut rows = Vec::new();
    for line in reader.lines() {
        let line = line?;
        if !line.trim().is_empty() {
            rows.push(serde_json::from_str(&line)?);
        }
    }
    Ok(rows)
}

fn extension(language: &str) -> &'static str {
    match language {
        "python" => "py",
        "typescript" => "ts",
        "javascript" => "js",
        "go" => "go",
        "rust" => "rs",
        _ => "txt",
    }
}

fn verdict(outcome: &sci_verify::VerifyOutcome) -> &'static str {
    match outcome {
        sci_verify::VerifyOutcome::Equal { .. } => "Equal",
        sci_verify::VerifyOutcome::Different { .. } => "Different",
        sci_verify::VerifyOutcome::Unknown { .. } => "Unknown",
    }
}

type Verdict = (String, &'static str, Option<String>, f64);

fn cross_lang(negatives: &str, positives: &str, out: &str, threads: usize) -> Result<()> {
    let contract = sci_core::compare::polyglot_contract();
    let mut rows = jsonl(negatives)?;
    rows.extend(jsonl(positives)?);
    let start = Instant::now();
    let verbose = std::env::var_os("K3_VERBOSE").is_some();
    let chunk = rows.len().div_ceil(threads.max(1)).max(1);
    let results: Vec<Vec<Verdict>> = std::thread::scope(|scope| {
        let handles: Vec<_> = rows
            .chunks(chunk)
            .map(|part| {
                let contract = &contract;
                scope.spawn(move || {
                    part.iter()
                        .map(|row| {
                            let text = |key: &str| row[key].as_str().unwrap_or_default();
                            let left = format!("left.{}", extension(text("left_lang")));
                            let right = format!("right.{}", extension(text("right_lang")));
                            let began = Instant::now();
                            let outcome = sci_core::compare::verify_polyglot_sources(
                                (&left, text("left_source")),
                                (&right, text("right_source")),
                                contract,
                                Duration::from_secs(10),
                            );
                            let elapsed = ms(began);
                            let reason = match &outcome {
                                sci_verify::VerifyOutcome::Unknown { missing, .. } if verbose => {
                                    Some(format!(
                                        "{}->{}:{}",
                                        text("left_lang"),
                                        text("right_lang"),
                                        missing.first().cloned().unwrap_or_default()
                                    ))
                                }
                                _ => None,
                            };
                            (
                                text("pair_id").to_owned(),
                                verdict(&outcome),
                                reason,
                                elapsed,
                            )
                        })
                        .collect()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("worker"))
            .collect()
    });
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut counts = BTreeMap::<String, usize>::new();
    let mut reasons = BTreeMap::<String, usize>::new();
    let mut latencies = Vec::new();
    for (id, verdict, reason, elapsed) in results.into_iter().flatten() {
        *counts.entry(format!("{}:{verdict}", &id[..1])).or_default() += 1;
        if let Some(reason) = reason {
            *reasons.entry(format!("{}:{reason}", &id[..1])).or_default() += 1;
        }
        latencies.push(elapsed);
        writeln!(file, "{}", json!({"pair_id": id, "verdict": verdict}))?;
    }
    file.flush()?;
    latencies.sort_by(f64::total_cmp);
    eprintln!(
        "{}",
        json!({"counts": counts, "pairs": latencies.len(), "threads": threads,
            "elapsed_s": start.elapsed().as_secs_f64(),
            "pair_ms": {"p50": percentile(&latencies, 0.50), "p95": percentile(&latencies, 0.95),
                "max": latencies.last()},
            "contract": {"input_bound": contract.input_bound, "max_seq_len": contract.max_seq_len,
                "rust_release": contract.rust_release, "dynamic_params": contract.dynamic_params}})
    );
    for (reason, n) in reasons {
        eprintln!("{n}\t{reason}");
    }
    Ok(())
}

/// Nearest-rank percentile of sorted values (same rule as the scorer).
fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// Enforcing gate policy: the exclusions required by the bench README (at
/// any directory depth) plus the repository-specific extras recorded in
/// `repos.lock`, and a 300 s budget for the one cold repository index.
/// Interactive tools keep the default budgets (`check_diff`: 3 s). The
/// policy is the same for every query and every diff of a repository.
fn policy_toml(extra: &[String]) -> String {
    let mut exclude: Vec<String> = [
        "node_modules",
        "dist",
        "build",
        "vendor",
        "migrations",
        "examples",
        "samples",
        "demos",
        "fixtures",
        ".venv",
    ]
    .iter()
    .flat_map(|dir| [format!("{dir}/**"), format!("**/{dir}/**")])
    .collect();
    exclude.extend(["**/*.min.js".into(), "**/*.bundle.js".into()]);
    exclude.extend(extra.iter().cloned());
    format!(
        "version = 1\nmode = \"enforce\"\nindex_timeout_ms = 300000\nexclude = {}\n",
        serde_json::to_string(&exclude).expect("strings")
    )
}

fn git_command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    for (key, value) in [
        ("GIT_AUTHOR_NAME", "k3-harness"),
        ("GIT_AUTHOR_EMAIL", "k3-harness@localhost"),
        ("GIT_COMMITTER_NAME", "k3-harness"),
        ("GIT_COMMITTER_EMAIL", "k3-harness@localhost"),
        ("GIT_AUTHOR_DATE", "2026-12-19T00:00:00Z"),
        ("GIT_COMMITTER_DATE", "2026-12-19T00:00:00Z"),
    ] {
        command.env(key, value);
    }
    command
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git_command(dir, args).output()?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn git_stdin(dir: &Path, args: &[&str], input: &str) -> Result<()> {
    let mut child = git_command(dir, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(input.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(())
}

/// Pin the gate policy on top of the bench commit in the throwaway clone
/// (plumbing only: a child of the pinned SHA whose tree adds the policy
/// file; no tracked source file changes). Returns the new base revision.
fn prepare(dir: &Path, pinned: &str, extra: &[String]) -> Result<String> {
    git(dir, &["checkout", "-q", "--force", "--detach", pinned])?;
    git(dir, &["clean", "-q", "-fdx"])?;
    std::fs::write(dir.join(".sci-gate.toml"), policy_toml(extra))?;
    git(dir, &["add", ".sci-gate.toml"])?;
    let tree = git(dir, &["write-tree"])?;
    let commit = git(
        dir,
        &["commit-tree", &tree, "-p", pinned, "-m", "k3 gate policy"],
    )?;
    git(dir, &["checkout", "-q", "--force", "--detach", &commit])?;
    // Drop any analysis cache so the first index is a cold one.
    match std::fs::remove_dir_all(dir.join(".git/sci-v1")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    Ok(commit)
}

type Pins = BTreeMap<String, (String, Vec<String>)>;

fn lock(workspace: &Path) -> Result<Pins> {
    let lock: Value = serde_json::from_str(&std::fs::read_to_string(
        workspace.join("bench/v3_polyglot/repos.lock"),
    )?)?;
    let mut repos = BTreeMap::new();
    for (slug, repo) in lock["repos"].as_object().ok_or("repos")? {
        let commit = repo["head_commit"]
            .as_str()
            .ok_or("head_commit")?
            .to_owned();
        let extra = repo["extra_exclusions"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        repos.insert(slug.clone(), (commit, extra));
    }
    Ok(repos)
}

/// Index one prepared clone; returns (snapshot id, cold summary).
fn index(engine: &sci_core::Engine, base: &str) -> Result<(String, Value)> {
    let start = Instant::now();
    let response = engine.execute(
        sci_core::Tool::IndexRepository,
        json!({"repo": ".", "head": base}),
    )?;
    let cold = ms(start);
    let id = response.json["snapshot_id"]
        .as_str()
        .ok_or_else(|| format!("index failed: {}", response.json))?
        .to_owned();
    let data = &response.json["data"];
    let mut reasons = BTreeMap::<String, usize>::new();
    for entry in data["excluded_files"].as_array().into_iter().flatten() {
        let reason = entry["reason"].as_str().unwrap_or("?").to_owned();
        *reasons.entry(reason).or_default() += 1;
    }
    let start = Instant::now();
    let warm = engine.execute(
        sci_core::Tool::UpdateIndex,
        json!({"repo":".","base":base,"head":base}),
    )?;
    let elapsed = ms(start);
    if warm.json["verdict"] != "PASS" || warm.json["data"]["reindexed_functions"] != 0 {
        return Err(format!("warm index failed: {}", warm.json).into());
    }
    let mut summary = json!({
        "warm_update_index_ms": elapsed,
        "cold_index_ms": cold,
        "verdict": response.json["verdict"],
        "excluded_files": data["excluded_files"].as_array().map_or(0, Vec::len),
        "excluded_reasons": reasons,
        "skipped_files": data["skipped_files"].as_array().map(Vec::len),
    });
    for (key, value) in data.as_object().into_iter().flatten() {
        if value.is_number() || value.is_boolean() {
            summary[key] = value.clone();
        }
    }
    Ok((id, summary))
}

/// Synthetic warm-up drafts (never taken from the bench), cycled to reach
/// the per-repository warm-up count.
const WARMUPS: [(&str, &str); 5] = [
    (
        "python",
        "def warm(xs, k):\n    total = 0\n    for x in xs:\n        if x > k:\n            total += x\n    return total\n",
    ),
    (
        "typescript",
        "function warm(xs: number[], k: number): number {\n  let t = 0;\n  for (const x of xs) { if (x > k) { t += x; } }\n  return t;\n}\n",
    ),
    (
        "javascript",
        "function warm(xs, k) {\n  let t = 0;\n  for (const x of xs) { if (x > k) { t += x; } }\n  return t;\n}\n",
    ),
    (
        "go",
        "func warm(xs []int, k int) int {\n\tt := 0\n\tfor _, x := range xs {\n\t\tif x > k {\n\t\t\tt += x\n\t\t}\n\t}\n\treturn t\n}\n",
    ),
    (
        "rust",
        "fn warm(xs: &[i64], k: i64) -> i64 {\n    let mut t = 0;\n    for x in xs { if *x > k { t += *x; } }\n    t\n}\n",
    ),
];

fn lookup(
    engine: &sci_core::Engine,
    snapshot: &str,
    language: &str,
    source: &str,
) -> Result<(Value, f64)> {
    let start = Instant::now();
    let response = engine.execute(
        sci_core::Tool::FindExistingImplementation,
        json!({"repo": ".", "snapshot_id": snapshot, "limit": 10,
            "query": {"source": source, "language": language}}),
    )?;
    Ok((response.json, ms(start)))
}

/// Map an engine candidate to the bench's (path, 1-based line span, simple
/// symbol) convention: Python spans include decorator lines.
fn to_bench(candidate: &Value, root: &Path, files: &mut BTreeMap<String, String>) -> Option<Value> {
    let location = &candidate["location"];
    let path = location["path"].as_str()?;
    let start = location["start_byte"].as_u64()? as usize;
    let end = location["end_byte"].as_u64()? as usize;
    let text = files
        .entry(path.to_owned())
        .or_insert_with(|| std::fs::read_to_string(root.join(path)).unwrap_or_default());
    if end > text.len() || start >= end {
        return None;
    }
    let line_of = |byte: usize| {
        text.as_bytes()[..byte]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    };
    let mut first = line_of(start);
    let last = line_of(end - 1);
    if path.ends_with(".py") {
        let lines: Vec<&str> = text.split('\n').collect();
        let indent = |line: &str| line.len() - line.trim_start().len();
        let own = indent(lines[first - 1]);
        let mut row = first - 1;
        while row > 0 {
            let line = lines[row - 1];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || indent(line) < own {
                break;
            }
            if indent(line) == own && trimmed.starts_with('@') {
                first = row;
            } else if indent(line) == own && !trimmed.starts_with([')', ']', '}']) {
                break;
            }
            row -= 1;
        }
    }
    let name = candidate["name"].as_str().unwrap_or_default();
    let symbol = name.rsplit(['.', ':']).next().unwrap_or(name);
    Some(json!({"path": path, "span_lines": [first, last], "symbol": symbol}))
}

/// Deterministic Fisher-Yates driven by a SplitMix64 stream.
fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    for i in (1..items.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

fn seed(repo: &str) -> u64 {
    repo.bytes().fold(0x5c13_2026_1219_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

const WARMUPS_PER_REPO: usize = 24;

fn retrieval(queries: &str, repos_dir: &str, out: &str) -> Result<()> {
    let pins = lock(&std::env::current_dir()?)?;
    let mut by_repo = BTreeMap::<String, Vec<Value>>::new();
    for row in jsonl(queries)? {
        // Only the id, repository, draft and draft language are kept.
        let compact = json!({"query_id": row["query_id"], "repo": row["repo"],
            "draft_language": row["draft_language"], "draft_source": row["draft_source"]});
        by_repo
            .entry(row["repo"].as_str().ok_or("repo")?.to_owned())
            .or_default()
            .push(compact);
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut report = BTreeMap::new();
    for (repo, mut rows) in by_repo {
        let (pinned, extra) = pins.get(&repo).ok_or("repo missing from lock")?;
        let root = Path::new(repos_dir).join(&repo);
        let base = prepare(&root, pinned, extra)?;
        let engine = sci_core::Engine::new(&root)?;
        let (snapshot, summary) = index(&engine, &base)?;
        let mut warm = Vec::new();
        for n in 0..WARMUPS_PER_REPO {
            let (language, source) = WARMUPS[n % WARMUPS.len()];
            let (_, latency) = lookup(&engine, &snapshot, language, source)?;
            warm.push(latency);
            writeln!(
                file,
                "{}",
                json!({"phase": "warmup", "repo": repo, "latency_ms": latency})
            )?;
        }
        shuffle(&mut rows, seed(&repo));
        let mut files = BTreeMap::new();
        let mut latencies = Vec::new();
        let mut verdicts = BTreeMap::<String, usize>::new();
        for row in &rows {
            let language = row["draft_language"].as_str().ok_or("draft_language")?;
            let source = row["draft_source"].as_str().ok_or("draft_source")?;
            let (response, latency) = lookup(&engine, &snapshot, language, source)?;
            latencies.push(latency);
            let code = response["reason"]["code"].as_str().unwrap_or("OK");
            let key = format!("{}:{code}", response["verdict"].as_str().unwrap_or("?"));
            *verdicts.entry(key).or_default() += 1;
            let results: Vec<Value> = response["similar_candidates"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .take(10)
                        .filter_map(|candidate| to_bench(candidate, &root, &mut files))
                        .collect()
                })
                .unwrap_or_default();
            writeln!(
                file,
                "{}",
                json!({"phase": "query", "query_id": row["query_id"], "results": results,
                    "latency_ms": latency})
            )?;
        }
        latencies.sort_by(f64::total_cmp);
        warm.sort_by(f64::total_cmp);
        let entry = json!({"index": summary, "warmups": warm.len(),
            "warmup_p95_ms": percentile(&warm, 0.95),
            "queries": rows.len(), "query_p50_ms": percentile(&latencies, 0.5),
            "query_p95_ms": percentile(&latencies, 0.95), "query_max_ms": latencies.last(),
            "verdicts": verdicts});
        eprintln!("{repo}: {entry}");
        report.insert(repo, entry);
    }
    file.flush()?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// Paths a unified diff touches (`+++ b/<path>` headers).
fn touched(diff: &str) -> Vec<String> {
    diff.lines()
        .filter_map(|line| line.strip_prefix("+++ b/"))
        .map(str::to_owned)
        .collect()
}

fn check(engine: &sci_core::Engine, base: &str) -> Result<(sci_core::Response, f64)> {
    let start = Instant::now();
    let response = engine.execute(
        sci_core::Tool::CheckDiff,
        json!({"repo": ".", "base": base, "head": "WORKTREE"}),
    )?;
    Ok((response, ms(start)))
}

fn p58p59(manifest: &str, repos_dir: &str, out: &str) -> Result<()> {
    let pins = lock(&std::env::current_dir()?)?;
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(manifest)?)?;
    // Negative and positive diffs are merged and shuffled per repository;
    // only the id, repository and diff text are read.
    let mut by_repo = BTreeMap::<String, Vec<(String, String)>>::new();
    for key in ["negative_diffs", "positive_diffs"] {
        for item in manifest[key].as_array().ok_or("diffs")? {
            by_repo
                .entry(item["repo"].as_str().ok_or("repo")?.to_owned())
                .or_default()
                .push((
                    item["diff_id"].as_str().ok_or("diff_id")?.to_owned(),
                    item["diff"].as_str().ok_or("diff")?.to_owned(),
                ));
        }
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut report = BTreeMap::new();
    for (repo, mut diffs) in by_repo {
        let (pinned, extra) = pins.get(&repo).ok_or("repo missing from lock")?;
        let root = Path::new(repos_dir).join(&repo);
        let base = prepare(&root, pinned, extra)?;
        let engine = sci_core::Engine::new(&root)?;
        let (_, summary) = index(&engine, &base)?;
        let mut warm = Vec::new();
        for _ in 0..WARMUPS_PER_REPO {
            // The clean worktree against its own base exercises capture,
            // the tagged base corpus and the gate without any bench diff.
            let (response, latency) = check(&engine, &base)?;
            if response.blocking {
                return Err(format!("{repo}: the clean worktree blocks").into());
            }
            warm.push(latency);
            writeln!(
                file,
                "{}",
                json!({"phase": "warmup", "repo": repo, "latency_ms": latency})
            )?;
        }
        shuffle(&mut diffs, seed(&repo).rotate_left(17));
        let mut latencies = Vec::new();
        let mut verdicts = BTreeMap::<String, usize>::new();
        let mut timeouts = 0;
        let mut blocked = Vec::new();
        for (id, diff) in &diffs {
            git_stdin(&root, &["apply", "--whitespace=nowarn", "-"], diff)?;
            let result = check(&engine, &base);
            let mut restore = vec!["checkout".to_owned(), "-q".into(), "--".into()];
            restore.extend(touched(diff));
            git(
                &root,
                &restore.iter().map(String::as_str).collect::<Vec<_>>(),
            )?;
            let (response, latency) = result?;
            latencies.push(latency);
            let verdict = response.json["verdict"].as_str().unwrap_or("?");
            let code = response.json["reason"]["code"].as_str().unwrap_or("OK");
            timeouts += usize::from(code == "TIMEOUT");
            *verdicts.entry(format!("{verdict}:{code}")).or_default() += 1;
            if response.blocking {
                blocked.push(id.clone());
            }
            writeln!(
                file,
                "{}",
                json!({"phase": "diff", "diff_id": id, "blocked": response.blocking,
                    "latency_ms": latency})
            )?;
        }
        latencies.sort_by(f64::total_cmp);
        warm.sort_by(f64::total_cmp);
        let entry = json!({"index": summary, "warmups": warm.len(),
            "warmup_p95_ms": percentile(&warm, 0.95), "diffs": diffs.len(),
            "diff_p50_ms": percentile(&latencies, 0.5), "diff_p95_ms": percentile(&latencies, 0.95),
            "diff_max_ms": latencies.last(), "verdicts": verdicts, "timeouts": timeouts,
            "blocked": blocked.len()});
        eprintln!("{repo}: {entry}");
        report.insert(repo, entry);
    }
    file.flush()?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("cross-lang") if (5..=6).contains(&args.len()) => cross_lang(
            &args[2],
            &args[3],
            &args[4],
            args.get(5).and_then(|n| n.parse().ok()).unwrap_or(1),
        ),
        Some("retrieval") if args.len() == 5 => retrieval(&args[2], &args[3], &args[4]),
        Some("p58p59") if args.len() == 5 => p58p59(&args[2], &args[3], &args[4]),
        _ => Err(
            "usage: eval_polyglot_v3 (cross-lang <neg> <pos> <out> [threads] | \
                  retrieval <queries> <repos_dir> <out> | p58p59 <manifest> <repos_dir> <out>)"
                .into(),
        ),
    }
}
