# Adding a Language to Semantic Code Intelligence (v3.0)

This guide walks through adding a new programming language frontend to SCI while preserving deterministic analysis, soundness of equivalence proofs, ABI v2 stability, and strict MIT / Apache-2.0 licensing.

## Architecture overview

SCI separates syntax lowering, semantic law verification, declarative cost modeling, and repository gating across explicit crates:

```text
sci-ir          Shared IR v1/v2 data model, Dialect, Frontend trait, validator
sci-probes      Pinned behavioral LawSet loaded from verdicts.json (SHA-256 verified)
sci-cost        Declarative TOML cost catalogs (crates/sci-cost/catalog/*.toml)
sci-frontend-*  One crate per grammar/ecosystem (py, ts, go, rs, ...)
sci-norm        LawSet-gated normalization, e-graph, and loop lifting
sci-verify      LawSet-gated equivalence and cross-language verification
sci-core        Frontend dispatch, policy defaults, snapshot indexing, MCP/CLI engine
```

Rule of thumb: **never** guess cross-language equivalence from method names alone, **never** drop unknown syntax silently (emit `Knowledge::Unknown(UnknownOrigin)` with conservative `EffectMask`), and keep Python's IR v1 reference pipeline intact so `bench/v3_abi/check_abi_v2.py --verify` stays byte-identical.

## 1. Choose a permissive Tree-sitter grammar

Verify the grammar crate's license in `Cargo.toml` before adding it to the workspace:
- Only MIT, Apache-2.0, BSD, ISC, or compatible dual licenses are allowed.
- Reject GPL/AGPL-only crates, generated assets with unclear origin, or unpinned vendored scanners.
- Check compatibility with the locked `tree-sitter` version in `Cargo.toml` (currently `0.25.10`).

## 2. Extend `crates/sci-ir`

1. In `crates/sci-ir/src/model.rs`, add the new `Language` variant (with its canonical lowercase wire name) and update all exhaustive `match` arms (`canonical.rs`, `knowledge.rs`, `metrics.rs`, `validate.rs`, and `lib.rs` re-exports).
2. In `crates/sci-ir/src/frontend.rs`, add the `Dialect` variant(s), file-extension mapping in `Dialect::from_path`, and language mapping in `Dialect::language`.
3. Keep `SCHEMA_VERSION` (v1) and `SCHEMA_VERSION_V2` (v2) untouched unless the IR structure itself changes; if the schema changes, bump the schema constant and add an explicit migration adapter plus cache-key invalidation in `sci-store`.

## 3. Create `crates/sci-frontend-<lang>`

Follow the layout used by `crates/sci-frontend-ts`, `crates/sci-frontend-go`, and `crates/sci-frontend-rs`:

```text
crates/sci-frontend-<lang>/
  Cargo.toml
  src/
    lib.rs          Public <Lang>Frontend implementing sci_ir::Frontend
    scope.rs        Qualified symbol names, imports, lexical/block scopes
    types.rs        Conservative local receiver/type inference
    lower.rs        Module-level lowering, deterministic IDs, canonical order
    lower/
      expr.rs       Expressions, calls, literals, operator semantics
      flow.rs       Control flow, loops, error edges, PHI placement
  tests/
    lowering.rs     Round-trip validation and determinism tests
```

Key invariants:
- Assign `FileId`, `FnId`, `InstId`, and `ValueId` in deterministic source order.
- Emit UTF-8 half-open byte `Span`s.
- Populate `Value.types` and `CallSite.targets` as `Knowledge::Exact` **only** when closed and proven; use `Conditional`, `Approx`, or `Unknown(UnknownOrigin)` otherwise.
- Preserve partial parses: lower surrounding functions and record `OriginKind::PartialParse` on unparsed regions.
- Exclude generated/minified/vendored paths explicitly before lowering and record each exclusion reason (`Lowered::Excluded`).
- Every returned `Lowered::Module(module)` must pass `module.validate()` and produce byte-identical `to_canonical_json()` across repeated parses.

## 4. Register the frontend in `crates/sci-core`

1. Add the crate dependency to the workspace `Cargo.toml` and `crates/sci-core/Cargo.toml`.
2. In `crates/sci-core/src/frontends.rs`, dispatch the new `Dialect` variant(s) inside `lower_path` to `<Lang>Frontend::new().lower(input)`.
3. In `crates/sci-core/src/policy.rs`, add the new file glob(s) to `DEFAULT_INCLUDE`.
4. In `crates/sci-core/src/contract.rs`, add the language name(s) to `SNIPPET_LANGUAGES` if `find_existing_implementation` should accept in-memory drafts in that language.
5. Update `GRAMMARS` in `crates/sci-core/src/lib.rs` so `sci doctor --json` reports the newly compiled grammar.
6. Update the default `.sci-gate.toml` template in `crates/sci-cli/src/init.rs` if the extension should be included by default.

## 5. Add behavioral probes and pin `verdicts.json`

Every rewrite, lift, or cross-language equivalence rule in `sci-norm` and `sci-verify` is fail-closed unless backed by Docker-verified probe cells in `crates/sci-probes/data/verdicts.json`:

1. Add a harness under `ml/sci_probes/harness/<lang>/` and pin the runtime container image digest in `ml/sci_probes/images.lock`.
2. Cover every law family (`division`, `division_par_zero`, `entiers`, `flottants`, `egalite`, `chaines`, `nul_et_indefini`, `tri`, `exceptions`, `alias`, plus sequence/loop cells if applicable).
3. Run the probe suite twice from a clean environment under hardened Docker (`--network none --read-only --cap-drop ALL --security-opt no-new-privileges`) and verify byte-identical canonical JSON outputs.
4. Review diffs and update the pinned SHA-256 digest in `crates/sci-probes/src/manifest.rs`.

A failing or missing cell automatically disables that law for the new language and invalidates cached proofs.

## 6. Add a declarative TOML cost catalog

1. Create `crates/sci-cost/catalog/<lang>.toml` using `schema = 3` (matching `python312.toml`, `ecmascript.toml`, `go.toml`, and `rust.toml`).
2. Cite a public upstream source URL and version range for every `[[entry]]`.
3. Provide all six cost dimensions (`cpu_ops`, `peak_ram_bytes`, `alloc_volume_bytes`, `db_roundtrips`, `http_roundtrips`, `sql_rows_scanned`) using exact rational expressions—never floating-point constants.
4. Validate with `python3 bench/v3_catalog/validate_catalog.py --self-test` and include the file in `crates/sci-cost/src/v3/catalog.rs` via `include_str!`.

## 7. Validate before shipping

Run all verification gates before committing:

```bash
cargo fmt --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p sci-mcp -p sci-cli --no-default-features --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=1
cargo test --locked --workspace --all-features -- --test-threads=1
python3 bench/v3_abi/check_abi_v2.py --verify
python3 bench/v3_catalog/validate_catalog.py --self-test
python3 release/v3/generate_release_artifacts.py
```

Also extend the polyglot benchmark suites (`bench/v3_polyglot/` for retrieval `Recall@10 >= 0.90`, zero false proofs on cross-language negatives, and P58/P59 `check_diff` precision/latency; `bench/agent_ab/` if adding an end-to-end agent domain) and record exact measured results before claiming support.
