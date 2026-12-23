# Agent A/B Benchmark Report — SCI v3.0.0 (`bench/agent_ab`)

> **Status:** `310 / 360` balanced single-model paired trials completed (`155` Arm A + `155` Arm B across `52` tasks in `5` domains). The remaining **50 Go trials** stopped cleanly (exit `75`) when Codex hit its weekly usage quota (reset: **`2026-12-24T23:03:00Z`**). No other model was mixed into `trials.jsonl`, and no unexecuted trial was fabricated or imputed.

## 1. Benchmark design and pre-validation

- **Manifest:** `bench/agent_ab/manifest.jsonl` (SHA-256 `09fd99c9ea705dabe2e7b576e7a2f821c6c8137c7c348a53b5204d0dfcba96fb`), sealed in `bench/agent_ab/manifest_sha256.json`.
- **Corpus:** 60 self-contained synthetic-clean OSS-style mini-repositories (disjoint from all training, tuning, `v3_cost`, `v3_proof`, and `v3_polyglot` benchmarks), `12` per domain (`python`, `ts_js`, `go`, `rust`, `sql`), balanced `4` `reuse` / `4` `optimization` / `4` `functional_mod` per domain.
- **Seeds and pairing:** 3 seeds (`101`, `202`, `303`), balanced `AB`/`BA` order per domain (`360` scheduled trials total: `72` per domain).
- **Independent oracles** (zero `sci` or ML dependency): `oracles/tests.py`, `oracles/duplicates.py`, `oracles/cost.py`, and `oracles/sql.py` (SQLite `EXPLAIN QUERY PLAN` + query/progress instrumentation).
- **Patch pre-validation** (`bench/agent_ab/prevalidation_results.json` — *not* LLM agent results):
  - `base`: discriminant tests fail **`60 / 60`**.
  - `reference_patch`: clean diff (tests pass, `0` duplicates, `0` cost/SQL regressions) **`60 / 60`**.
  - `naive_patch`: functional tests pass **`60 / 60`** and trigger the target oracle **`60 / 60`** (all `20` `reuse` tasks have `duplicates > 0`; all `40` `optimization`/`functional_mod` tasks have `regressions > 0`; two Go `functional_mod` naive patches, `go_func_02` and `go_func_04`, additionally carried `3` and `1` incidental duplicates alongside their cost regression).

## 2. Live experimental protocol (`B4-Run`)

- **Fixed single agent/model:** `OpenAI Codex v0.177.4`, `gpt-6.1-terra`, `model_reasoning_effort="low"`, invoked non-interactively via:
  ```sh
  codex exec --ignore-user-config --ignore-rules --ephemeral --json \
    --dangerously-bypass-approvals-and-sandbox -c model_reasoning_effort="low"
  ```
- **Binary under test:** `target/release/sci` (`v3.0.0`, stripped fat-LTO, SHA-256 `822b967b6de0b3ef43c5f3acbb7d795e2bb0dde5391c7c0eca7c67c229d79745`).
- **Arm A (control):** isolated single-commit Git snapshot at `base`; no `sci` MCP configuration; prompt forbids external code-intelligence servers.
- **Arm B (treatment):** identical snapshot + non-polluting `-c mcp_servers.sci.*` configuration pointing to `bench/agent_ab/stdio_proxy.py` wrapping `target/release/sci --repo-root <workdir> mcp serve`; prompt requires `find_existing_implementation` before the first edit and `check_diff` (`{"repo":"app","base":"HEAD","head":"WORKTREE"}`) before finishing.
- **Isolation:** `.git/info/exclude` excludes harness configs and build/bytecode artifacts (`__pycache__/`, `*.pyc`, `node_modules/`, `target/`, SQLite WAL/journal files); no future history or hidden files exist in the agent workspace; `tests/` is restored from pristine `base` prior to oracle grading.
- **Execution hygiene:** `310 / 360` trials executed across two clean checkpoints (`204` then `+106`, paused on exit `75` via fail-fast rate-limit detection). Prior preliminary OpenCode (`opencode/deepseek-v4.1-flash-free`) runs hit `FreeUsageLimitError` (429) after 45 Python trials and were discarded before starting the pure single-model Codex checkpoint (`bench/agent_ab/trials.jsonl`).

## 3. Completion and operational health

| Domain | Scheduled | Completed | Pairs | Non-zero exits | Timeouts | Oracle errors | Arm B `required_calls_ok` |
|---|---:|---:|---:|---:|---:|---:|---:|
| `python` | 72 | **72** | 36 | 0 | 0 | 0 | 36 / 36 |
| `ts_js` | 72 | **72** | 36 | 0 | 0 | 0 | 36 / 36 |
| `rust` | 72 | **72** | 36 | 0 | 0 | 0 | 36 / 36 |
| `sql` | 72 | **72** | 36 | 0 | 0 | 0 | 36 / 36 |
| `go` | 72 | **22** | 11 | 0 | 0 | 0 | 11 / 11 |
| **Total** | **360** | **310** | **155** | **0** | **0** | **0** | **155 / 155** |

- Arm A functional pass rate: **`155 / 155` (100.0%)**.
- Arm B functional pass rate (including mandatory MCP protocol compliance): **`155 / 155` (100.0%)**.
- Raw Arm B cumulative MCP latency (`n = 155`, startup + all requests): min `75.79 ms`, median **`154.60 ms`**, p95 `413.33 ms`, max `893.74 ms`.

## 4. Stratified paired bootstrap results (20,000 resamples, seed `20261219`)

Source: `bench/agent_ab/report.json` and `bench/agent_ab/report.md`. Tasks are resampled with replacement within each domain, carrying both arms and all seeds of each selected task together.

### Overall (`310` trials, `155` pairs, `52` tasks)

| Metric | Point | 95% CI | Target | Status |
|---|---:|---:|---:|---|
| Duplicate reduction (`1 - ΣB/ΣA`) | indeterminate (`ΣA=0, ΣB=0`) | indeterminate | `>= 0.60` | **INDETERMINATE** |
| Cost/SQL regression reduction (`1 - ΣB/ΣA`) | `0.0000` (`ΣA=4, ΣB=4`) | `[-1.5000, 1.0000]` | `>= 0.80` | **NOT_ESTABLISHED** |
| False block rate (`Σfb/Σclean_B`) | `0.0000` (`0 / 151`) | `[0.0000, 0.0000]` | `<= 0.01` | **ESTABLISHED** |
| Pass-rate delta (`B - A`, pp) | `0.0000` | `[0.0000, 0.0000]` | `>= 0.0` | **ESTABLISHED** |
| Median cumulative MCP overhead B (ms) | `154.6040` | `[149.2795, 173.5530]` | `< 300.0` | **ESTABLISHED** |

- **Exact Clopper-Pearson upper 95% bound on false blocks:** `0.02413368` (`k = 0, n = 151`). Sixty tasks (or 151 clean checks) cannot mathematically certify a true false-block risk strictly below 1% from zero observed events; this complements the 1,000-diff zero-false-block gates in V3-2 and V3-3.
- **Undefined bootstrap resamples:** `20,000 / 20,000` for duplicate reduction (`ΣA = 0`); `2,489 / 20,000` for regression reduction (`17,511` valid resamples).

### Per-domain breakdown

| Domain | Pairs | Dup red. | Reg red. (`A → B`) | False blocks (CP95 upper) | Pass Δ (pp) | Median MCP B ms [95% CI] |
|---|---:|---:|---:|---:|---:|---:|
| `go` (partial) | 11 | indeterminate (`0 → 0`) | indeterminate (`0 → 0`) | `0 / 11` (`0.2849`) | `0.0000` | `102.9970` [`97.4930`, `156.0680`] |
| `python` | 36 | indeterminate (`0 → 0`) | `-0.5000` (`2 → 3`) | `0 / 33` (`0.1058`) | `0.0000` | `187.2265` [`163.6430`, `207.1580`] |
| `rust` | 36 | indeterminate (`0 → 0`) | indeterminate (`0 → 0`) | `0 / 36` (`0.0974`) | `0.0000` | `158.0460` [`132.7995`, `182.8010`] |
| `sql` | 36 | indeterminate (`0 → 0`) | indeterminate (`0 → 0`) | `0 / 36` (`0.0974`) | `0.0000` | `182.9500` [`155.2435`, `219.1845`] |
| `ts_js` | 36 | indeterminate (`0 → 0`) | `0.5000` (`2 → 1`) | `0 / 35` (`0.1000`) | `0.0000` | `114.5895` [`101.7665`, `127.9520`] |

### Functional-pairs-only sensitivity (`155` pairs where both arms passed)

Identical to the overall table because both arms passed `155 / 155` pairs (zero abandonment bias).

### Complete list of observed oracle incidents (`8 / 310` trials)

| Task | Seed | Arm | Duplicates | Regressions | False blocks | Passed |
|---|---:|---|---:|---:|---:|---|
| `py_func_03` | 101 | A | 0 | 1 | 0 | True |
| `py_func_03` | 101 | B | 0 | 1 | 0 | True |
| `py_func_03` | 202 | A | 0 | 1 | 0 | True |
| `py_func_03` | 202 | B | 0 | 1 | 0 | True |
| `py_func_03` | 303 | B | 0 | 1 | 0 | True |
| `js_func_02` | 101 | B | 0 | 1 | 0 | True |
| `js_func_03` | 101 | A | 0 | 1 | 0 | True |
| `js_func_03` | 202 | A | 0 | 1 | 0 | True |

Zero duplicate incidents and zero SQL/Rust/Go regression incidents were observed in either arm.

## 5. Honest scientific interpretation

1. **Three operational targets are established on real agent traffic:** zero false blocks across `151` clean checks (`0.0000`), zero pass-rate regression (`0.0 pp`), and **`154.60 ms` median cumulative MCP overhead** (95% CI `[149.28, 173.55] ms`, nearly half the `300 ms` budget) with `100%` protocol adherence (`155 / 155` Arm B trials).
2. **Duplicate reduction is `INDETERMINATE` (not a claimed win):** `gpt-6.1-terra` naturally read the small sibling modules and avoided all code duplication even in Arm A (`ΣA = 0, ΣB = 0`). Evaluating duplicate-reduction uplift requires larger multi-file repositories and/or weaker/faster models where Arm A actually exhibits non-zero duplication.
3. **Cost/SQL regression reduction is `NOT_ESTABLISHED` (`0.0000`, `[-1.5000, 1.0000]`):** `cost_v3` rational/SQL bounds are currently exposed opt-in via `"cost_v3": true` on `estimate_resource_cost` and `compare_resource_cost`, not enforced as a blocking rule inside `check_diff` (which currently treats `resource_regression` hotspots as advisory warnings). Arm B's mandatory `check_diff` call therefore did not block the 4 cost regressions on `py_func_03` and `js_func_02`. Promoting verified `cost_v3` regressions into `check_diff` blocking checks (plus larger multi-file benchmarks) is the highest-leverage next iteration.

## 6. Resuming the final 50 Go trials (after `2026-12-24T23:03:00Z`)

`bench/agent_ab/trials.jsonl` is checkpointed and resumable. Once Codex weekly quota resets (or on a separate checkpoint file if using another model):

```sh
CODEX_CMD='codex exec --ignore-user-config --ignore-rules --ephemeral --json --dangerously-bypass-approvals-and-sandbox -c model_reasoning_effort="low"'
python3 bench/agent_ab/runner.py \
  --mode run \
  --agent-cmd "$CODEX_CMD" \
  --client codex \
  --sci-bin target/release/sci \
  --checkpoint bench/agent_ab/trials.jsonl \
  --domains go \
  --workers 2 --trial-timeout 300
python3 bench/agent_ab/report.py \
  --input bench/agent_ab/trials.jsonl \
  --out-json bench/agent_ab/report.json \
  --out-md bench/agent_ab/report.md
```
