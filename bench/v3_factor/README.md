# V3-2 P58/P59 Factorizable-Duplicates Corpus (frozen)

Frozen Python corpus and evaluator for `find_factorizable_duplicates` /
`check_diff` P58/P59 gates described in
`docs/research/v3-blueprint-from-sqg.md` §3.3.

## Contents

| File | Role |
|---|---|
| `build_factor_bench.py` | Deterministic corpus and diff builder + seal writer |
| `candidates.jsonl.gz` | 367 sealed candidate pairs with expected eligibility labels |
| `negative_diffs.jsonl.gz` | 1,000 clean negative diffs (must cause 0 false blocks) |
| `positive_diffs.jsonl.gz` | 120 positive diffs introducing genuine P58/P59 duplicates |
| `manifest_sha256.json` | SHA-256 seal and corpus counts |
| `eval_factor.py` | Fail-closed evaluator, Wilson + component 95% CIs, gate checks |
| `test_factor_bench.py` | Unit tests |
| `README.md` | This schema and protocol description |

## Corpus

### Candidates (`candidates.jsonl.gz`)

Each line is one candidate pair:

```json
{
  "id": "cand-0001",
  "component": "comp-01",
  "project": "project-01",
  "category": "factorizable_single",
  "expected_factorizable": true,
  "expected_verdict": "factorizable",
  "reason": "pure_clone_single_terminal_return_meets_thresholds",
  "trap_kind": null,
  "template": "B",
  "tuple_output": false,
  "left_path": "src/package_01/module_0001.py",
  "right_path": "src/package_04/module_0001.py",
  "left_function": "compute_0001_a",
  "right_function": "compute_0001_b",
  "left_source": "...Python function source...",
  "right_source": "...Python function source...",
  "left_features": {"logic_lines": 23, "branches": 9},
  "right_features": {"logic_lines": 23, "branches": 9},
  "left_logic_lines": 23,
  "left_branches": 9,
  "right_logic_lines": 23,
  "right_branches": 9
}
```

Categories (367 candidates, 110 expected factorizable):

* `factorizable_single` (70) and `factorizable_tuple_output` (40): pure
  clones with textual-identity bodies, single normal terminal return (single
  output or verified tuple output), `>= 8` logic lines and `>= 6` branches on
  both sides, normal paths, expected factorizable (`true`).
* `near_miss_lines` (50): identical clones with fewer than 8 logic lines
  (6) and >= 6 branches; expected `false`.
* `near_miss_branches` (50): identical clones with >= 8 logic lines (12) and
  fewer than 6 branches (0); expected `false`.
* `excluded_path` (56): clones meeting thresholds whose path contains an
  excluded component (`examples/`, `samples/`, `demos/`, `fixtures/`,
  `migrations/`, `vendor/`, `generated/`), 8 per token; expected `false`.
* `impure_mutation`, `impure_aliasing`, `impure_opaque`,
  `impure_nonlocal_global` (15/15/15/10): threshold-meeting clones carrying
  one effect/alias/opaque-call/global trap (`trap_kind`); expected `false`.
* `multi_output_return_trap` (46): multiple normal exits and mixed
  single/tuple outputs; expected `false`.

### Diff corpora

`negative_diffs.jsonl.gz` has exactly **1,000 clean negative diffs** across 10
categories x 100 (comment/docstring only, whitespace formatting, single-local
rename, sub-threshold small helper, operator bug fix, clone added only under
an excluded path token, small test-file change, imports only, dead-code
deletion, and threshold-boundary near-miss duplicate). A block on any of them
is a false block.

`positive_diffs.jsonl.gz` has **120 positive diffs** (40 each):
`add_clone_same_file`, `two_new_clones_in_one_diff`, and
`modify_function_to_clone`, all introducing genuine factorizable duplicates in
non-excluded paths.

Both diff files share this record schema: `id`, `kind` (`negative`/`positive`),
`component`, `project`, `path`, `category`, `expected_blocked`, `before_source`,
`after_source`, `diff` (unified diff with `--- a/<path>` / `+++ b/<path>`),
`before_sha256`, `after_sha256`; negatives add `clean_reason`, positives add
`positive_kind`.

## Analyzer prediction schema

`evaluate_predictions` / `eval_factor.py` accept one JSON object per line
(unified file or separate `--candidate-predictions` and
`--diff-predictions` files). IDs are matched against the sealed corpus.

```json
{"id": "cand-0001", "predicted": true, "latency_ms": 1.2}
{"id": "negdiff-0001", "blocked": false, "latency_ms": 4.2, "mode": "warm", "timed_out": false}
```

* Candidate: `predicted` boolean (alias `factorizable`); `null` or a missing
  record counts as an abstention and not a predicted duplicate.
* Diff: `blocked` boolean (or `verdict`: `block`/`pass`), `latency_ms`
  nonnegative finite number, `mode`: `"warm"` (default) or `"cold"` (alias
  `warm`: bool), `timed_out` boolean (alias `timeout`). `timed_out: true`
  increments the timeout count and is not used as a latency sample.
* Missing diff records count as abstentions and are treated as not blocked.
* Duplicate or unknown prediction IDs are errors. Seal verification is
  fail-closed before evaluation.

## Metrics, intervals and gate

* Candidate precision = `TP / (TP + FP)` over all candidate predictions
  (expected factorizable vs all non-factorizable categories); abstained
  records are not predicted positives.
* False blocks = blocked `negative_diffs`; gate requires **exactly 0**.
* Positive diff recall = blocked `positive_diffs / 120` (reported, not a
  gate).
* Warm `check_diff` latency p50/p95/max and cold latency are reported;
  timeouts are reported separately for warm and cold.
* Two-sided 95% **Wilson intervals** are published for precision, recall,
  positive-diff recall, and false-block rate. **Component-level bootstrap
  95% CIs** (2,000 resamples over the 12 corpus components, seeded) are
  published for precision, recall, and false-block rate.
* Per-project counts, abstentions, precision and recall are reported.

Gate checks (all must pass; report lists each `name`, `passed`, `detail` and
`failures`, CLI exits 1 on gate failure and 2 on input/seal error):

1. `precision_ge_95pct` — real precision `>= 0.95`.
2. `zero_false_blocks` — `false_blocks == 0` on the 1,000 negative diffs.
3. `warm_check_diff_p95_lt_300ms` — at least one warm sample and p95 `< 300`
   ms.
4. `warm_timeouts_zero` — no warm diff timeouts.

## Commands

```sh
cd bench/v3_factor
python3 build_factor_bench.py               # deterministic rebuild + seal
python3 -m unittest test_factor_bench.py    # mandatory verification
python3 eval_factor.py --verify-only        # SHA-256 seal check
python3 eval_factor.py --predictions analyzer.jsonl --out report.json
```

`--n-bootstrap` and `--seed` control component bootstrap CIs.
