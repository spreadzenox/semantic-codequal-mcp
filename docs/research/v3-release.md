# SCI v3.0.0 — Release Engineering & Supply-Chain Record (`Q4`)

## 1. Binary profiles (`x86_64-unknown-linux-gnu`)

Built from locked `Cargo.lock` with `CARGO_BUILD_JOBS=2`. Target ceiling: **`< 50,000,000` bytes** stripped uncompressed executable. Full raw metrics: [release/v3/binary-profiles.json](../../release/v3/binary-profiles.json).

| Metric | `[profile.release]` (recommended) | `[profile.release-small]` |
|---|---:|---:|
| Cargo flags | `opt-level=3`, `lto=fat`, `codegen-units=1`, `strip=symbols` | `inherits=release`, `opt-level=z` |
| Size (bytes) | **`25,668,832`** (`24.48 MiB`, 51.3% of cap) | **`18,603,936`** (`17.74 MiB`, 37.2% of cap) |
| `.text` section (bytes) | `16,030,806` | `8,721,222` |
| `.rodata` section (bytes) | `7,165,456` | `7,099,088` |
| `.eh_frame` / `.gcc_except_table` | `1,036,372` / `551,660` | `1,364,072` / `440,128` |
| `initial_index` p50 / p95 (`1,040` fns) | **`720.95` / `765.27 ms`** | `964.70` / `973.19 ms` |
| `cold_read` p50 / p95 | **`184.14` / `192.08 ms`** | `253.31` / `258.17 ms` |
| `warm_read` p50 / p95 | **`15.48` / `19.85 ms`** | `15.97` / `23.95 ms` |
| `warm_diff` p50 / p95 / p99 | **`105.02` / `121.18` / `124.75 ms`** | `126.71` / `147.33` / `166.47 ms` |
| Peak child RSS | `36,848 KiB` | `34,272 KiB` |
| Dynamic libraries (`ldd`) | `linux-vdso`, `libgcc_s`, `libm`, `libc`, `ld-linux-x86-64` | identical |
| SHA-256 | `822b967b6de0b3ef43c5f3acbb7d795e2bb0dde5391c7c0eca7c67c229d79745` | `04677dd15580f81c41810130192d62259c6ea70f93ddf04f0f4dc3b4fd2ac6af` |

**Decision:** ship **`[profile.release]`** as the default binary (`25.7 MB`, half the ceiling, `21.6%` faster warm `check_diff` p95 and `33.8%` faster cold indexing than `release-small`). Keep `[profile.release-small]` (`18.6 MB`) available via `cargo build --locked --profile release-small -p sci-cli` for size-constrained environments.

**Optional features:**
- Default build (`sci-cli`): includes `http` (`axum`), excludes `ml` (`sci-ml`/`tract-onnx`).
- Stdio-only build (`--no-default-features`): drops `axum` and HTTP transport (`48/48` tests pass across `sci-mcp` + `sci-cli`).
- Optional ML build (`--features ml`): links `sci-ml`/`tract-onnx` with strict fail-closed loading (`audit_passed == true`).

## 2. Clean-environment verification

Tested `target/release/sci` with `env -i PATH=/tmp/sci_clean_env_test/bin HOME=/tmp/sci_clean_env_test/home`, where `bin/` contained **only** symlinks to `git` and `sh` (zero `python3`, `node`, `go`, `rustc`, `cargo`, `z3`, `docker`, model weights, or network):

1. `sci --version` → exit `0` (`sci 3.0.0`).
2. `sci --repo-root <repo> doctor --json` → exit `0`, `deterministic_ready: true`, `self_test.ok: true` (`17 ms`), `z3_available: false`, `ml_compiled: false`.
3. `sci --repo-root <repo> check-staged` (clean index) → exit `0`, `PASS` / `NO_STAGED_CHANGES` (`32.25 ms`).
4. `sci --repo-root <repo> check-staged` (staged 6-branch duplicate under `mode = "enforce"`) → exit `1`, `FAIL`, `P4_DEMONSTRATED`, `VERIFIED_HELPER` (`124.0 ms`).
5. `sci --repo-root <repo> init --client claude --dry-run` → exit `0`.

**Host glibc note:** compiled against `ldd (Debian GLIBC 2.41-12+deb13u6) 2.41`. Running inside offline `node:22-bookworm` (glibc `2.36`) exited `0` and printed `sci 3.0.0` with a non-fatal weak-symbol notice for `GLIBC_2.39`. For maximum distro portability, CI release builds should target an older glibc baseline (e.g., `manylinux` / Ubuntu 22.04) or musl.

## 3. Cross-platform status

Only `x86_64-unknown-linux-gnu` was built and verified on this Linux VPS. Native builds and signing for `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin`, and `x86_64-pc-windows-msvc` remain for dedicated CI runners.

## 4. SBOM, licenses, and IP quarantine

- Generated via `release/v3/generate_release_artifacts.py`:
  - `release/v3/SPDX-SBOM.json` (SPDX 2.3 JSON, `246` packages, `16` workspace crates, `680` `DEPENDS_ON`/`DESCRIBES` relationships, `Cargo.lock` SHA-256 recorded).
  - `release/v3/THIRD_PARTY_NOTICES.md` (full sorted inventory).
  - `release/v3/SHA256SUMS` (verified via `sha256sum -c`).
- License gate: **`0` missing licenses**, **`0` GPL/AGPL-only crates**. All 5 embedded Tree-sitter grammars are MIT; `sqlparser 0.58.0` is Apache-2.0.
- Quarantine check: `0` occurrences of private client identifiers across `crates/`, `release/v3/`, `bench/agent_ab/`, `README.md`, and V3 docs.

## 5. Cloud compute & disk hygiene

- Wave V3-1..V3-4 GPU spend: **`$0.00`** (Modal `Spend limit = $0` untouched; `0` active volumes).
- Local workspace footprint: `data/` `15G`, `models/` `44M` (total `~15.0G <= 30 GiB`), `bench/agent_ab/` `7.0M` (`<= 15 MiB`), `release/v3/` `392K`.

## 6. Release readiness verdict

- **Deterministic engine `sci v3.0.0` (CLI + MCP stdio/HTTP, polyglot Python/TS/JS/Go/Rust + SQL):** **READY** (pending cross-OS CI builds and signing).
- **Live Agent A/B statistical certification (`B4-Run`):** **PARTIAL (`310 / 360`)** — 3/5 targets `ESTABLISHED` (`0/151` false blocks, `0.0 pp` pass delta, `154.60 ms` median MCP overhead); duplicate reduction `INDETERMINATE`; cost/SQL regression reduction `NOT_ESTABLISHED`; final `50` Go trials deferred by Codex weekly quota until `2026-12-24T23:03Z`.
- **Optional v2 ML bundle:** remains fail-closed (`audit_passed = false`, not shipped).
