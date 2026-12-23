# `bench/agent_ab` — 60-task paired agent A/B benchmark (B4-Prep)

This directory contains the complete, offline, reproducible **60-task paired
coding-agent A/B benchmark** prepared by `V3-4 B4-Prep`.  It is ready for
`B4-Run` to execute real coding-agent trials once `M4`/`C4`/`K4` merge and
`target/release/sci` is rebuilt.

Pre-validation summary from the generated `prevalidation_results.json`:
**60/60** tasks have `base` failing the discriminant tests, **60/60**
`reference_patch` are clean diffs (tests pass, 0 duplicates, 0 cost/SQL
regressions), and **60/60** `naive_patch` pass functional tests while
triggering their intended oracle (20 duplicate triggers across `reuse`
tasks, 40 cost/SQL regression triggers across `optimization` and
`functional_mod` tasks). Breakdown note: all 20 `reuse` naive patches have
`duplicates > 0`; all 20 `optimization` and all 20 `functional_mod` naive
patches have `regressions > 0`. Two Go `functional_mod` naive patches
(`go_func_02`, `go_func_04`) additionally trigger small incidental duplicate
counts (3 and 1) alongside their intended cost regression; this does not
change their manifest target oracle (`cost`).

> **Honesty / scope.** `B4-Prep` does **not** execute any LLM coding-agent
> trials.  `prevalidation_results.json` is a *patch pre-validation* report:
> it checks that `base` fails the discriminant tests, `reference_patch` is a
> clean diff (tests pass, zero duplicates, zero cost/SQL regressions) and
> `naive_patch` triggers the intended independent oracle.  It is **not** an
> Arm A versus Arm B agent experiment and must never be presented as one.

## Corpus provenance and licensing

The 60 tasks are self-contained **synthetic-clean OSS-style mini-repositories**
authored cleanly for this benchmark.  They are disjoint from all training,
tuning, `v3_cost`, `v3_proof` and `v3_polyglot` datasets/corpora and contain
zero `sci`/ML-ground-truth, zero Sellia/`bemind-graph`/private-client
references, and zero GPL/AGPL code.  They are intended to be redistributed
under MIT OR Apache-2.0 with the rest of the repository.  No historical
upstream patches, future Git history, hidden patches, oracle configs or
workload scripts are ever copied into an agent workspace.

Layout:

| Path | Purpose |
|---|---|
| `manifest.jsonl` | 60 sealed task records (5 domains × 12 tasks; 4 `reuse`, 4 `optimization`, 4 `functional_mod` per domain) |
| `manifest_sha256.json` | SHA-256 of `manifest.jsonl`, every task `base` tree + `issue.md`, every hidden patch/config/workload file, and all oracle modules |
| `tasks/<domain>/<task_id>/base/` | agent-visible repository snapshot, including its functional tests in `tests/` |
| `tasks/<domain>/<task_id>/issue.md` | clean task statement used identically in Arm A and Arm B |
| `hidden/<task_id>/` | `reference_patch.diff`, `naive_patch.diff`, `oracle.json` and optional hidden workload (never copied to the agent workspace) |
| `oracles/{__init__,tests,duplicates,cost,sql}.py` | independent oracles (no `sci`, no ML model, no network) |
| `stdio_proxy.py` | transparent JSON-RPC stdio timing proxy around `sci mcp serve` |
| `runner.py` | `--mode prevalidate`, `--mode dry-run`, `--mode run` |
| `report.py` | paired per-task seed aggregation, 20,000 stratified bootstrap, JSON+Markdown report |
| `prevalidation_results.json` | generated patch pre-validation report (see disclaimer above) |
| `test_agent_ab.py` | `unittest` suite for manifest/schedule/isolation/proxy/report/oracles |

Exact balance in `manifest.jsonl`: `python`, `ts_js`, `go`, `rust`, `sql` ×
12 tasks, with 4 `reuse`, 4 `optimization` and 4 `functional_mod` per domain.
Each task has seeds `[101, 202, 303]` and an `arm_order` list of `AB`/`BA`
per seed; across each domain there are exactly 18 `AB` and 18 `BA` task-seed
orders (36 order entries, 72 schedule trials per domain, 360 trials total).

## Independent oracles and pre-validation semantics

- **`oracles/tests.py`** — copies the workspace, restores pristine `tests/`
  from the task base (preventing test tampering), runs `tests_cmd` in an
  isolated process/container and reports `passed`, exit code, stdout/stderr
  tails and elapsed ms.
- **`oracles/duplicates.py`** — Python `ast` structural normalization
  (identifiers/literals/docstrings/comments stripped) plus tokenized
  brace/token-window clone detection for JS/TS, Go, Rust and SQL.  Tests,
  migrations and caches are excluded.  Only newly added blocks (>= 8 logic
  lines / matching an existing helper or another added block) are counted.
- **`oracles/cost.py`** — runs task-specific controlled workloads at
  configured input sizes (`n = [..]`) on base and patched repositories,
  measuring real elapsed/operation metrics per size.  Flags a confirmed
  large multiplicative regression or asymptotic superlinear scaling, with
  incidents deduplicated by root cause.
- **`oracles/sql.py`** — executes task-specific deterministic seeded SQLite
  workloads through an instrumented connection wrapper + `set_trace_callback`
  + `EXPLAIN QUERY PLAN` + SQLite progress-handler ticks, comparing base vs
  patched roundtrips, full scans (`SCAN` vs indexed `SEARCH`, alias-aware),
  estimated rows visited and SQL work.  Incidents are deduplicated by root
  cause.
- **False-block definition helper**: `oracles.is_clean_diff(...)` returns
  `True` exactly when `passed == True` AND `duplicates == 0` AND
  `regressions == 0`.  A correct non-regressing diff that SCI blocks is a
  false block.

Notice that `naive_patch` for `reuse` tasks triggers the `duplicates` oracle
while still passing functional tests; `optimization` and `functional_mod`
naive patches pass functional tests while triggering `cost` or `sql`
regressions.  Exact pre-validation counts are stored in
`prevalidation_results.json` under `summary`.

## Runtime requirements and execution modes

Observed locally for B4-Prep: Python 3.13.5 (stdlib `sqlite3` 3.46.1), Node
v20.19.2, `rustc` 1.100.1, and the cached Docker image `golang:1.24-alpine`.
No network, package download or `cargo build` is needed.

| Domain | Runtime field | Execution mode | Test command |
|---|---|---|---|
| `python` | `python3-local` | local `python3` | `python3 -m unittest discover -s tests -t . -v` |
| `ts_js` | `node-local` | local `node` (ESM `.js`, built-in `node:test`) | `node --test tests` |
| `go` | `docker:golang:1.24-alpine` | offline hardened Docker (`--network none --read-only --cap-drop ALL --security-opt no-new-privileges --pids-limit 128 --memory 2g --cpus 2 --tmpfs /tmp:rw,exec,nosuid,nodev,size=256m --tmpfs /work:rw,exec,nosuid,nodev,size=512m --user 65534:65534`; an ephemeral Go build cache is bind-mounted read-write and removed at the end of a run) | `go test ./...` |
| `rust` | `rustc-local` | local `rustc` via `bash tests/run.sh` (offline; no Cargo registry) | `bash tests/run.sh` |
| `sql` | `python3-sqlite-local` | local `python3` + stdlib `sqlite3` | `python3 -m unittest discover -s tests -t . -v` |

If the host lacks local runtimes, the same JSON/ESM/Rust/Go repositories can
also be run in the cached pinned images (`python:3.13-alpine`,
`node:22-bookworm`, `rust:1.86-alpine`) with an offline hardened invocation;
`runner.py` dispatches according to each manifest entry's `runtime`.

## Commands

Run from the repository root (`/tmp/sci-wt-b4prep` during B4-Prep):

```bash
# 1. Pre-validate all 60 tasks × {base, reference_patch, naive_patch}.
python3 bench/agent_ab/runner.py \
  --mode prevalidate \
  --out bench/agent_ab/prevalidation_results.json

# 2. Verify the 360-trial schedule, AB/BA balance and hidden-file isolation.
python3 bench/agent_ab/runner.py --mode dry-run

# 3. Real coding-agent trials (NOT run by B4-Prep). Example staged run:
python3 bench/agent_ab/runner.py \
  --mode run \
  --agent-cmd "opencode run -m opencode-go/deepseek-v4.1-flash --format json --auto" \
  --client opencode \
  --sci-bin target/release/sci \
  --checkpoint bench/agent_ab/trials.jsonl \
  --tasks-limit 5 --domains python --seeds 101

# 4. Aggregate trials: 20,000 stratified paired bootstrap resamples.
python3 bench/agent_ab/report.py \
  --input bench/agent_ab/trials.jsonl \
  --out-json bench/agent_ab/report.json \
  --out-md bench/agent_ab/report.md

# 5. Harness, oracle, proxy and report tests.
python3 -m unittest bench/agent_ab/test_agent_ab.py -v
```

### Real agent run protocol (`--mode run`)

- Each trial (`task × seed × arm`) runs in a fresh temporary directory: an
  isolated copy of `base` initialized as a Git repository with a single
  initial commit and no future history or hidden files.  The temporary
  directory is always deleted after recording the patch and oracle outputs.
- **Arm A** writes no `sci` MCP config and its prompt forbids using `sci` or
  any external code-intelligence service.
- **Arm B** writes client config (`opencode.json` by default, or
  `.mcp.json` / `.cursor/mcp.json` / `.codex/config.toml` for
  `--client claude|cursor|codex`) whose `sci` server command is
  `python3 stdio_proxy.py --worktree <workdir> --log <proxy.jsonl> -- <sci_bin> --repo-root <workdir> mcp serve`.
  Its prompt requires calling `find_existing_implementation` before making
  edits and calling `check_diff` with `{"base":"HEAD","head":"WORKTREE"}`
  before finishing.  Harness config files are excluded from the captured
  patch via `.git/info/exclude`.
- The proxy is byte-transparent on stdout, logs monotonic microsecond
  `latency_us`/`ttfb_us` per JSON-RPC request, separates `startup`,
  `initialize`, `find_existing_implementation`, `check_diff` and other tool
  calls, and logs whether `find_existing_implementation` happened before the
  first worktree write and whether `check_diff` was called after the last
  write.  Missing required Arm B calls make the trial count as failed.
- Trial records include `passed`, `oracle_passed`, `duplicates`,
  `regressions`, `mcp_micros` (startup + cumulative MCP request latency),
  `required_calls_ok`, `clean_checks` (1 for an Arm B trial with an
  oracle-clean diff) and `false_blocks` (1 if that clean diff was blocked by
  SCI `check_diff`).  Checkpointing is append-only JSONL keyed by
  `(task_id, seed, arm)` and resumes automatically.
- Optional flags: `--tasks-limit`, `--domains`, `--seeds`, `--trial-timeout`,
  `--agent-cmd` (`{prompt}` placeholder supported; otherwise prompt appended).

### Statistical report (`report.py`)

`report.py` aggregates seeds per task first and runs 20,000 stratified paired
bootstrap resamples: tasks are resampled with replacement within each of the
5 domains, carrying both arms and all seeds of each selected task together.
It reports point estimates + 95% percentile CIs for: duplicate reduction
`1 - ΣB/ΣA` (target ≥ 0.60), cost/SQL regression reduction `1 - ΣB/ΣA`
(target ≥ 0.80), false-block rate `Σfalse_blocks/Σclean_checks_B` (target
≤ 0.01, with exact Clopper-Pearson upper 95% binomial bound), pass-rate delta
in percentage points (target ≥ 0), and median cumulative Arm B MCP overhead
in ms (target < 300 ms).  A zero denominator, empty clean-check sample or
missing Arm B trial yields `INDETERMINATE`; a CI straddling a threshold is
classified `NOT_ESTABLISHED` (never presented as a win).  It also emits a
`functional_pairs_only` sensitivity check (only seed pairs where both arms
passed, to expose apparent gains from abandonment/failure) and a per-domain
breakdown.  Sixty tasks cannot certify a < 1% false-block risk with zero
events; the exact upper bound is reported alongside the bootstrap rate.
