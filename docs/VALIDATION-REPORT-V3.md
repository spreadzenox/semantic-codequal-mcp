# Validation Report — Semantic Code Intelligence v3.0.0

Consolidated certification record for **SCI v3.0.0** (*Universal Deterministic Semantic, Cost & SQL Agent Gate*), covering Waves V3-1 through V3-4 (`MIT OR Apache-2.0`, zero GPL/AGPL-only Rust dependencies, zero private/client artifacts).

> **Summary verdict:** The deterministic v3.0.0 single-binary engine (`25,668,832` bytes default / `18,603,936` bytes `release-small`), all Wave V3-1, V3-2, and V3-3 gates, MCP 3-revision compatibility, `sci init`/`doctor`/`check-staged`, clean-env independence, SPDX 2.3 SBOM, and ABI v2 parity **all PASS**. In Wave V3-4's live Agent A/B experiment (`bench/agent_ab/`), `310 / 360` balanced single-model Codex trials completed cleanly (`0` false blocks / `151` clean checks, `0.0 pp` pass delta, `154.60 ms` median cumulative MCP overhead); duplicate reduction is `INDETERMINATE` (`ΣA=ΣB=0`), cost/SQL regression reduction is `NOT_ESTABLISHED` (`0.0000`, `[-1.5, 1.0]`), and the final `50` Go trials await Codex's weekly quota reset (`2026-12-24T23:03Z`).

## 1. Wave-by-wave certification matrix

| Wave | Milestone | Primary evidence | Gate result |
|---|---|---|---|
| **V3-1** | `sci-cost` v3 exact rationals, `sci-sql` DDL/ORM/planner, 13 TOML catalogs (180 entries), 1,000-fn Docker cost/SQL gate | `cdf7e6f`, [v3-1-cost-sql-report.md](research/v3-1-cost-sql-report.md) | **PASS** — `500/500` TP, `500/500` TN, `0` FP/FN, `0` underestimations across `30,880` cells |
| **V3-2** | É13 loop lifting + `OPAQUE`/`VER` `OutcomeTree` sequence coverage & proof verifier | `6c7330e`, [v3-2-proof-report.md](research/v3-2-proof-report.md) | **PASS** — `8,996/10,000` (`89.96%`, CI `[88.222, 91.543]%`), `0/100,000` false proofs, `70%` positive recall |
| **V3-2** | Deterministic verifier pre-router | `1a5a96f`, [v3-2-router-report.md](research/v3-2-router-report.md) | **PASS** — `100%` agreement & retention on `20,000` pairs, warm p95 `0.070 ms` (replay `0.068 ms`) |
| **V3-2** | Bio-BLAST / SA-IS ablation (Holm 5%) | `1a5a96f`, [sota-v3-rust-ablation.md](research/sota-v3-rust-ablation.md) | **HONEST DROP** — all 5 contrasts dropped (`p >= 0.228`, truncation > 1%); baseline retained |
| **V3-2** | `find_factorizable_duplicates` (16th tool) & Python P58/P59 gate | `1a5a96f`, [v3-2-factorizable-report.md](research/v3-2-factorizable-report.md) | **PASS** — `55/55` precision (`100.0%`), `55/110` recall, `0/1,000` false blocks, warm p95 `121.41 ms` |
| **V3-3** | Polyglot IR v2 (`TS/TSX/JS/JSX`, `Go`, `Rust`), 1,917 Docker-verified probe cells (6 profiles) | `7c6ca1a`, `47fbd26`, `58c46e0`, `a4d9a4d`, `3e0241c` | **PASS** — `0` errors across `1,391` real OSS files (Zod, Hono, FastAPI, Clap); `verdicts.json` pinned (`ba5b4def...`) |
| **V3-3** | 10-repo polyglot retrieval (`find_existing_implementation`) | `a26435c`, [v3-3-polyglot-report.md](research/v3-3-polyglot-report.md) | **PASS** — `Recall@10 = 0.916` (`916/1,000`), warm p95 `48.23 ms` (`< 150 ms`), `0` skipped files |
| **V3-3** | Cross-language conditional equivalence (`xlang.rs`) | `a26435c`, [v3-3-polyglot-report.md](research/v3-3-polyglot-report.md) | **PASS** — `0/200,000` false proofs (`67,500` Different, `132,500` Unknown), `2,400/2,400` (`100%`) Equal recall |
| **V3-3** | 10-repo polyglot P58/P59 `check_diff` gate | `a26435c`, [v3-3-polyglot-report.md](research/v3-3-polyglot-report.md) | **PASS** — `113/120` TP (`precision = 1.000`, `recall = 94.17%`), `0/1,000` false blocks, warm p95 `276.68 ms` (`< 300 ms`) |
| **V3-4** | `v3.0.0`, optional `ml`/`http` features, fat-LTO profiles | `f05d270`, [v3-release.md](research/v3-release.md) | **PASS** — default `25.7 MB` (`121.18 ms` warm diff p95), `release-small` `18.6 MB` (`147.33 ms`) |
| **V3-4** | MCP 3 revisions (`2026-07-28`, `2025-11-25`, `2024-11-05`), `sci init`/`doctor`/`check-staged`, `Engine::check_staged`/`doctor_info` | `58aec21` | **PASS** — `767` default / `782` `--all-features` / `48` `--no-default-features` tests green |
| **V3-4** | Clean-environment test, SPDX 2.3 SBOM, notices, `ADDING-A-LANGUAGE.md` | `853a8e5`, [v3-release.md](research/v3-release.md) | **PASS** — `5/5` clean-env checks (`git`+`sh` only); `246` packages, `0` missing, `0` GPL-only |
| **V3-4** | Live 60-task Agent A/B benchmark (`bench/agent_ab/`) | [AGENT-AB-BENCHMARK-V3.md](AGENT-AB-BENCHMARK-V3.md) | **PARTIAL (310/360)** — 3/5 ESTABLISHED (`0/151` FB, `0.0 pp`, `154.60 ms`); dup `INDETERMINATE`; reg `NOT_ESTABLISHED`; `50` Go trials pending `2026-12-24T23:03Z` quota |

## 2. Detailed V3-1..V3-3 highlights

- **Cost/SQL (`V3-1`):** 6 cost units verified with zero underestimations across `30,880` Docker cells (`cpu_ops` `6,040`, `peak_ram_bytes` `6,040`, `alloc_volume_bytes` `6,040`, `db_roundtrips` `8,920`, `http_roundtrips` `640`, `sql_rows_scanned` `3,200`). All 13 declarative TOML catalogs (180 entries, digest `8ab344e4b28ac1f3b3fab6cebf8cce6b58305a9de358fc6620163344254c9c35`) pass `bench/v3_catalog/validate_catalog.py --self-test`.
- **Proof & coverage (`V3-2`):** `OPAQUE + VER` `OutcomeTree` raises combined closed/replayed Python coverage from `1.08%` (v2) to `89.96%` (`67.43%` without loop summaries, `2,954` functions rely on opaque loop summaries) with `0 / 100,000` false proofs and `0` replay failures.
- **Polyglot soundness (`V3-3`):** Across `10` pinned OSS repositories (`chi`, `clap`, `click`, `flask`, `full-stack-fastapi-template`, `hono`, `httpx`, `rich`, `sqlalchemy`, `zod`), all `10` indexes complete with `0` skipped files (`sqlalchemy`: `31,959` functions, search p95 `53.14 ms`). All `200,000` cross-language negatives produce `0` false proofs under `SCI_VERIFY_FORCE_FALLBACK=1` (internal solver, `dynamic_params=true`, `rust_release=false`).
- **Pre-existing v2 ML track (kept isolated & fail-closed):** Wave 6C left `models/v2_certified` empty (`audit_passed = false` because both distilled students failed Keep gates vs teachers on tune). Deterministic v3.0.0 builds do not link `sci-ml` or `tract-onnx` by default (`ML_FEATURE_ENABLED = false`).

## 3. V3-4 engineering and regression gates

- **ABI v2 lock:** `bench/v3_abi/check_abi_v2.py --verify` passes (`64` rows, baseline SHA-256 `1f16e290907152d412770089f8535ec69fc49481ad88f2341988e1899198d3a7`).
- **CLI/MCP parity:** `fixtures/m1_5/acceptance.py target/release/sci` passes (`17` responses matched across CLI/MCP and two independent replays, plus timeout and validation checks).
- **MCP revisions:** `crates/sci-mcp/tests/revisions.rs` validates `2026-07-28` (direct requests + strict per-request `_meta`, `-32602`/`-32022`), `2025-11-25` (`initialize` + `structuredContent` + text fallback), and `2024-11-05` (legacy negotiation, stripped `outputSchema`/`structuredContent`, compact JSON text).
- **CLI onboarding:** `sci init --client claude|codex|cursor|opencode [--hook] [--dry-run]`, `sci doctor --json` (temp-repo self-test in `~17–26 ms`, zero secret leakage), and `sci check-staged` (frozen Git index vs `HEAD`, ignores unstaged/untracked, trusted `HEAD` policy, unborn `HEAD`, deletes/renames, Unicode/spaces, gitlinks).
- **Supply chain & licensing:** `release/v3/SPDX-SBOM.json` (SPDX 2.3, `246` packages, `680` relationships) and `release/v3/THIRD_PARTY_NOTICES.md` confirm `0` missing licenses and `0` GPL/AGPL-only crates.
- **Quarantine check:** zero Sellia / `bemind-graph` / private-client references in shipped Rust crates, `release/v3/`, `bench/agent_ab/`, `README.md`, or V3 docs.

## 4. Known limitations & next steps

1. Complete the remaining **50 Go trials** in `bench/agent_ab/` after `2026-12-24T23:03Z` (see [AGENT-AB-BENCHMARK-V3.md](AGENT-AB-BENCHMARK-V3.md#6-resuming-the-final-50-go-trials-after-2026-12-24t230300z)).
2. Wire verified `cost_v3` regressions into `check_diff`'s blocking gate path (currently opt-in on `estimate_resource_cost`/`compare_resource_cost`) and add larger multi-file tasks to `bench/agent_ab/` to stress duplicate-reduction and cost-regression uplift.
3. Build and sign cross-platform release binaries (`aarch64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`) on native CI runners; only `x86_64-unknown-linux-gnu` was built on this host.
4. Resolve the pre-existing `g3_integration` env-var race under parallel `--all-features` tests (tests pass deterministically with `-- --test-threads=1`).
