# V3-3 Polyglot Bench (sealed corpus)

This directory contains the sealed V3-3 polyglot bench: a pinned ten-repository
retrieval set, 200,000 balanced cross-language negative pairs, 2,400 balanced
cross-language positive pairs, the P58/P59 blind duplicate/clean-diff manifest,
and an integrity/evaluator test suite.

## v3.0 -> v3.1 repairs (honest errata)

The sealed v3.0 corpus had two real defects caught by K3 and fixed honestly
in v3.1:

1. **`positive_div_floor` was mathematically false on negative integers.**
   Variant A computed `(x + k) // 3` while Variant B used floor-decomposition
   with truncating `/` and `%` semantics in Go/Rust; for example `x = -2`
   with `k = 10` yielded `8 // 3 = 2` vs `0 + 3 + 0 = 3`. Both variants in all
   five languages now begin with an explicit `if x < 0: return 0` (language
   syntax equivalents in Python, JavaScript, TypeScript, Go and Rust) before
   any division, making the 300 positive pairs genuinely equivalent on all
   integers. Representative inputs for `positive_div_floor` now include the
   negative witnesses `[-5], [-2], [-1]`, plus `[0], [1], [k], [k + 2]`; all
   fixed negative `x` outcomes are `num:0` and all executed comparisons have
   0 mismatches. The other seven positive families and all 200,000 negative
   pairs are unchanged.
2. **Retrieval drafts were eight cookie-cutter toy stubs (`Recall@10 = 0.078`).**
   `draft_gen.py` previously collapsed real OSS functions into eight generic
   templates with almost no structural resemblance to the targets. It is now
   a structural AST/CST cross-language translator: Python targets are parsed
   with stdlib `ast`; JavaScript/TypeScript, Go and Rust targets are tokenized
   and parsed with recursive brace-block statement and Pratt expression
   parsers (nested `if`/`else if`/`else`, loops, `switch`/`match`, `try`/
   `catch`/`finally`, returns/breaks/continues/throws, calls/member calls,
   indexing, collections, operators, literals). Each target's actual source is
   read read-only from the pinned repository checkout and rendered in a
   strictly different language while mirroring parameter arity, nested
   control-flow hierarchy, statement order, operators, call arity and literal
   shape. Every identifier/callee/method/field/string is masked
   (`fn_qNNN`, `pN`, `vN`, `cal_N`, `mN`, `fN`, `sN`) with `mask_verified`
   asserted. Sealed v3.1 stats: **1,000/1,000 distinct drafts, 992 distinct
   normalized shapes** (minimum 120 bytes), **0 mask failures**, **1,000/1,000
   syntactically valid** under stdlib `ast.parse`, Node `vm.Script` /
   `stripTypeScriptTypes`, Docker hardened `go/parser`, and host `rustc`
   `-Zunpretty=ast-tree` parsing; target-vs-draft source-reparsed median
   branch/loop control match is **1.0** (mean 0.9536, 933/1000 rows >= 0.8,
   892 exact vectors), and median operator match is **1.0** (mean 0.8369).
   Structurally, all 1,000 translated IRs preserve exact target counts for
   `if`, `else`, `for`, `while`, `switch`, `match`, `try`, `catch`, `finally`,
   `return`, `break`, `continue` and `throw`.

## Provenance and pinned repositories

`build_corpus.py` indexes ten pinned checkouts and records every repository
pin in `repos.lock`. It accepts `--repos-dir ~/.cache/k3_repos` (or
`E3_REPOS_DIR`) to read the pre-cloned pinned repositories in place, read-only,
without re-cloning or deleting them; the v3.1 rebuild used that option. When a
cached checkout carries an environment-only gate-policy commit atop the
upstream commit, the builder reads the pinned tree/commit read-only and keeps
the upstream lock SHA and date intact.
Every checkout is pinned to a 40-character commit SHA with an ISO-8601 commit
date, a permissive license verified from the repository `LICENSE` file
(MIT, BSD-3-Clause, or MIT OR Apache-2.0), and a recorded license SHA-256.
The required exclusions (`node_modules/**`, `dist/**`, `build/**`,
`vendor/**`, `*.min.js`, `*.bundle.js`, `migrations/**`, `examples/**`,
`samples/**`, `demos/**`, `fixtures/**`) plus repository-specific extras
(`backend/app/alembic/**`, `frontend/src/client/**` for
`full-stack-fastapi-template`) are applied before partitioning.

| repo | commit | commit date | license | indexed files | candidate fns | nontrivial fns | retrieval targets |
|---|---|---|---|---:|---:|---:|---|
| click | `656c391b60c93f2cb052967f7e9c66a8d678900d` | 2026-12-09T16:37:21-08:00 | BSD-3-Clause | 77 | 1,829 | 709 | 100 (python) |
| flask | `49943b5a94413a530761350f04e896f76e8d620e` | 2026-10-30T08:05:20-07:00 | BSD-3-Clause | 66 | 1,398 | 361 | 100 (python) |
| httpx | `e347fb5e93b91f7cf63a575f595f33db8d90fe20` | 2026-11-26T15:49:11Z | BSD-3-Clause | 60 | 1,133 | 500 | 100 (python) |
| rich | `7d1483398facc2a90e7dd247cf5a355980fb2d97` | 2026-12-14T10:37:02Z | MIT | 176 | 1,786 | 597 | 100 (python) |
| sqlalchemy | `ee6b3f96209770b7f491e0d87604255829d666c9` | 2026-12-17T18:00:28Z | MIT | 602 | 31,639 | 976 | 100 (python) |
| zod | `e3309646b9165cffa3e0af305d9c01f6167bc2da` | 2026-12-14T17:01:51-08:00 | MIT | 521 | 2,155 | 1,129 | 97 typescript, 3 javascript |
| hono | `e85c476c9122ce509be4d42e0f0500d45df02597` | 2026-12-19T13:46:21+09:00 | MIT | 418 | 1,500 | 959 | 99 typescript, 1 javascript |
| chi | `7a71d40988a63728d8a700c0667325ed29fd3933` | 2026-12-07T08:51:38-05:00 | MIT | 72 | 373 | 313 | 100 (go) |
| clap | `275db34ea9ac56b0f07bba784ab77a535bb492cc` | 2026-11-30T19:45:06-06:00 | MIT OR Apache-2.0 | 267 | 3,497 | 2,681 | 100 (rust) |
| full-stack-fastapi-template | `a79cf1cd4c4b3884b24a9361844726736ae423fb` | 2026-12-05T11:27:47Z | MIT | 130 | 353 | 295 | 27 python, 73 typescript |

### Partitions

For each repository the indexed non-excluded source files are split into three
pairwise-disjoint partitions (`retrieval`, `p58_p59`, `general`). Files are
ordered by SHA-256 of `repo:path`; the retrieval partition takes production
files (hash order, preferring non-test/non-doc code) until at least 155
nontrivial function candidates are covered, keeping real JavaScript target
files where available. `full-stack-fastapi-template` puts `backend/app/**`
plus SHA-ordered `frontend/src/**` TypeScript files into retrieval, then
alternates the remainder into `p58_p59` and `general`. Every partition is
non-empty and disjoint, and `repos.lock` records per-partition file and
candidate counts. No file outside the selected partitions is used by a
sealed artifact.

## Sealed artifacts

| artifact | rows | bytes | SHA-256 |
|---|---:|---:|---|
| `repos.lock` | 10 | 130,409 | `5a550695d5fa9ff8692b97d5bfac4bf08466a086eb45e9adb79f06fda43f2663` |
| `retrieval_queries.jsonl.gz` | 1,000 | 149,661 | `63546c1f74a0ce9fa09bf1e94a43f28c96627e393611e176e2db37c9ce83e4c5` |
| `cross_lang_negatives.jsonl.gz` | 200,000 | 2,849,643 | `a8ca8ab93cba2182dd0c6cfa86392c9c9a801536fe5de942c935fc7ae15929a9` |
| `cross_lang_positives.jsonl.gz` | 2,400 | 66,272 | `ef0be4207b52c50e0f73519e71e31ff005ead6d61b815fa1bd57bcce80a6d3d3` |
| `p58_p59_manifest.json` | 1,120 | 1,395,749 | `89a58d85c0afb9bb742fe65a7179c47847d328d2fa000f388d34534b5c73c0ba` |

`manifest_sha256.json` seals every artifact's SHA-256 digest, byte size and row
count, plus verification metadata (`manifest_sha256.json` self digest at build
time: `7d6aec326ef3112fd48f1c538cf07aadc85d738cb2df431fbb6a7608242ec897`).
The v3.0->v3.1 digests that changed are `retrieval_queries.jsonl.gz`,
`cross_lang_positives.jsonl.gz` and `manifest_sha256.json`; `repos.lock`,
`cross_lang_negatives.jsonl.gz` and `p58_p59_manifest.json` are byte-identical
to their v3.0 values.
All compressed artifacts are deterministic (`gzip` `mtime=0`).

### Retrieval queries (1,000)

`retrieval_queries.jsonl.gz` has 1,000 queries, exactly 100 per repository.
Each query targets a real nontrivial function span from that repository's
`retrieval` partition and includes `target_path`, `target_span_lines`,
`target_symbol_sha256`, an `acceptable_targets` entry, and a contract-derived
draft in a **different** language (`draft_language != target_language`).
Drafts are produced by `draft_gen.py`'s AST/CST structural cross-language
translator from each target's actual source read read-only from the pinned
repository. They preserve parameter arity, nested control-flow structure,
statement order, operators, call/indexing/collection shapes and numeric/string
literal shape while renaming every function/param/local/callee/method/field/
string literal to masked generic names (`fn_qNNN`, `pN`, `vN`, `cal_N`, `mN`,
`fN`, `sN`); they are structural renderings, not claimed semantic ports. Every
row passes `mask_verified == True` (no target symbol or revealing path token in
`draft_source`) plus real syntax validation in the draft language: `ast.parse`
for Python, Node `vm.Script`/`stripTypeScriptTypes` for JS/TS, hardened Docker
`go/parser` (`golang:1.24-alpine`) for Go, and host `rustc -Zunpretty=ast-tree`
(AST construction) for Rust.

Draft -> target counts (all 20 directed pairs represented and balanced within
each target language to within one):

| draft \ target | python | typescript | javascript | go | rust |
|---|---:|---:|---:|---:|---:|
| python | - | 68 | 1 | 25 | 25 |
| typescript | 132 | - | 1 | 25 | 25 |
| javascript | 132 | 67 | - | 25 | 25 |
| go | 132 | 67 | 1 | - | 25 |
| rust | 131 | 67 | 1 | 25 | - |

Per-repository target languages: click/flask/httpx/rich/sqlalchemy 100 python
each; zod 97 typescript + 3 javascript; hono 99 typescript + 1 javascript;
chi 100 go; clap 100 rust; full-stack-fastapi-template 27 python + 73
typescript.

### Cross-language negatives (200,000)

`cross_lang_negatives.jsonl.gz` has 200,000 rows, unique by
`(left_lang, right_lang, left_source, right_source)`. Every ordered pair of
distinct languages among the five languages has exactly 10,000 rows (20
directed pairs x 10,000 = 200,000). All 16 negative families are present:
the 10 probe families (`division`, `division_par_zero`, `entiers`,
`flottants`, `egalite`, `chaines`, `nul_et_indefini`, `tri`, `exceptions`,
`alias`) plus 6 structural/control-flow traps (`off_by_one`,
`short_circuit`, `mutation_order`, `loop_exit`, `boundary`, `precedence`).
Each family has 12,500 rows (625 parameter instantiations x 20 directed pairs)
and each directed pair covers every family with 625 rows. Every row carries a
non-empty divergent witness (`inputs`, `left_outcome`, `right_outcome`,
`divergence_reason`) where at least one outcome differs.

Directed counts: all 20 directed pairs (`python`, `typescript`,
`javascript`, `go`, `rust` ordered pairs, left != right) = 10,000 rows each.

### Cross-language positives (2,400)

`cross_lang_positives.jsonl.gz` has 2,400 rows, unique by canonical
`(left_lang, right_lang, left_source, right_source)`, balanced at 120 rows per
ordered directed language pair (20 x 120 = 2,400). All 8 positive families
(`int_add_comm`, `int_distribute`, `abs_diff_branch`, `loop_sum`,
`filter_keep`, `count_greater`, `bool_le_equiv`, `positive_div_floor`) have 300
rows each; every positive row's left and right outcomes agree on all inputs.
The 300 `positive_div_floor` rows use the guarded v3.1 templates (explicit
`x < 0 -> 0` in both variants in every language) and include negative witness
inputs `[-5], [-2], [-1]` whose recorded outcomes are all `num:0`.

### P58/P59 manifest (1,120 diffs)

`p58_p59_manifest.json` contains 1,000 clean negative diffs (100 per
repository, synthetic semantic-preserving single comment insertion after a
deterministic SHA-ordered code-line anchor in the `p58_p59` partition) and 120
positive duplicate-injection diffs (12 per repository; identical branch-rich
block appended to two distinct same-language files in the partition, verified
to have >=8 logical lines and >=6 branches per side). The protocol section
records blind evaluation sealing before thresholds, stratified sampling with
inclusion probabilities and anchor pool sizes, independent evaluators (2) plus
third-party adjudication, evaluator input shuffling/stripping, and acceptance
gates (precision >=0.95, false blocks 0, warm check_diff p95 <300 ms, >=20
warmups per repo).

## Execution verification (exact numbers)

Real execution verification is run on **representative parameter
instantiations of every unique `(template_id, language)` template side**.
There are 48 template sides per language (16 negative families x 2 policies +
8 positive families x 2 variants = 48) and 240 template sides total across the
five languages. For each side, 8 representative `t` values are compiled and
executed:

- negative `t` values (of 625): `0, 1, 2, 7, 31, 124, 311, 624` (min, small,
  parity/modulus transitions, max; `t` only enters source through scalar `k`);
- positive `t` values (of 15): `0, 1, 2, 3, 5, 9, 12, 14`.

That gives **1,920 executed representative instances** (384 per language) and
**3,520 executed calls** (704 per language), with **0 mismatches** against the
expected outcomes. The v3.1 `positive_div_floor` repair adds three negative
inputs per side (7 inputs instead of 4), adding 48 calls per language versus
the v3.0 count of 3,280 calls (656 per language); the executed instance count
is unchanged. Within that total, the `positive_div_floor` subset covers 80
representative instances (16 per language = 2 variants x 8 `t` values) and 560
calls (112 per language), including 240 explicit negative-`x` calls (48 per
language) for `[-5], [-2], [-1]`, all with 0 mismatches and expected outcome
`num:0`. The remaining **99,280** parameter instantiations (100,000 negative +
1,200 positive unique template-side sources total = 101,200; 101,200 - 1,920
= 99,280) are extrapolated from the explicit language-semantics reference
oracle in `pair_templates.py`; the extrapolation assumption is that each
verified template side's semantics are invariant in `t` apart from scalar `k`,
which is why min/max and modular-transition `t` values are executed. The
manifest's `coverage` block records these counts verbatim.

Per-language representative verification:

| language | runner | image / compiler | instances | calls | mismatches | elapsed (last build) |
|---|---|---|---:|---:|---:|---:|
| python | Docker | `python:3.13-alpine` (`sha256:b47659d21a60135f52f162f9a9234784dcef99bdbaf6cd57c8486bfd0eddb29d`) | 384 | 704 | 0 | 2.132 s |
| javascript | Docker | `node:22-bookworm` (`sha256:0e5f906573693feaa1e21057ebdcfdb5bd5021f050b2dc7c9deceb629c7da2a8`) | 384 | 704 | 0 | 1.814 s |
| typescript | Docker | `node:22-bookworm` (`sha256:0e5f906573693feaa1e21057ebdcfdb5bd5021f050b2dc7c9deceb629c7da2a8`) | 384 | 704 | 0 | 2.281 s |
| go | Docker | `golang:1.24-alpine` (`sha256:8bee1901f1e530bfb4a7850aa7a479d17ae3a18beb6e09064ed54cfd245b7191`) | 384 | 704 | 0 | 11.130 s |
| rust | host `rustc` | `rustc 1.100.1 (20ddd0171 2026-11-25)` with `-C opt-level=0` | 384 | 704 | 0 | 2.271 s |

All Docker runs use hardened flags:
`--rm -i --network none --read-only --cap-drop ALL --security-opt no-new-privileges --pids-limit 128 --memory 2g --cpus 2 --tmpfs /tmp:rw,size=256m --user 65534:65534`.
Go adds `--tmpfs /work:rw,exec,nosuid,nodev,size=512m` (rootless Docker, nobody
user 65534:65534). Rust compiles 384 representative functions into **8 compact
shards of 48 functions** (`rustc -C opt-level=0`), completing shard compilation
and execution in ~2.6 s (<15 s); temporary files live under
`/tmp/e3_rust_verify` and are removed after the run. All 20,240 Go template
sides are additionally structurally validated (`structural_validated: 20240`),
in addition to real compilation/execution of the 384 Go representatives.

Build timing for the full clean v3.1 rebuild
(`python3 bench/v3_polyglot/build_corpus.py --repos-dir ~/.cache/k3_repos`)
was 78.7 s wall-clock in the final environment run (well under 3 minutes),
including read-only indexing of the cached repos and hardened Docker
Go/JS/TS/Python syntax and execution checks; the sealed manifest records the
per-language execution timings above.

## Tests

Run from the repository root:

```sh
python3 -m unittest discover -s bench/v3_polyglot -p 'test_*.py' -v
```

`test_polyglot_bench.py` checks the lock pins/dates/licenses/partitions,
retrieval counts/masking/draft syntax/balance, structural draft fidelity
(1,000 distinct drafts, >100 normalized shapes rather than <=8 cookie-cutter
stubs, median branch/loop control match vs targets), negative counts/unique
pairs/20-pair x 10-family balance/witness divergence, positive uniqueness/
balance, the v3.1 `positive_div_floor` `x < 0` guards in both variants across
all five languages and negative-witness `num:0` outcomes in sealed positives,
P58/P59 completeness and protocol, manifest SHA-256/size/row agreement,
representative execution honesty/counts, README documentation, the
`eval_polyglot.py --emit-dummy` scorer smoke test, and total directory size
<=25 MiB.

## Caveats

- **Representative execution, not exhaustive 101,200-side execution.** 1,920
  representative instances across all 240 `(template_id, language)` sides are
  actually compiled/executed; the other 99,280 parameter instantiations rely
  on the reference oracle extrapolation described above. This was chosen so
  the corpus rebuild stays fast and the Rust shards finish in <15 s; the
  executed representatives cover every template family/policy/variant and
  edge `t` values.
- **Retrieval drafts are structural renderings, not semantic translations.**
  The retrieval bench measures locating a real target function from a masked
  cross-language structural draft (arity, nested control flow, statement
  order, operator/call/collection/literal shape); it is not a transpilation
  or semantic-equivalence benchmark. Draft Go syntax is checked with the real
  `go/parser` and Rust drafts with `rustc` AST construction (parse-only, since
  drafts are untyped structural sketches), not type checking.
- **Synthetic P58/P59 diffs.** Negative diffs are safe comment insertions and
  positive controls are synthetic duplicate injections; they validate the
  harness and bias/blinding protocol, not real-world developer PRs.
- **Pinned snapshot.** Commits are shallow-cloned pins; the lock records the
  exact SHAs so results are reproducible without network access to intervening
  history.
- **Go cold compile.** The Go representative run compiles the Go standard
  library in a fresh read-only container each build (observed ~13-18 s);
  Python/JS/TS and Rust verification are much faster. The Rust requirement of
  <15 s is met comfortably.
- **Host toolchain version.** Rust was verified with the host `rustc 1.100.1`
  (not the cached `rust:1.86-alpine` image); the exact compiler version is
  recorded in `manifest_sha256.json`.
