# V3-2 Bio-BLAST Ablation Corpus (frozen)

Frozen corpus and Holm-5% evaluator for the É10 / Bio-BLAST ablation described
in `docs/research/v3-blueprint-from-sqg.md` §3.2.

## Contents

| File | Role |
|---|---|
| `build_corpus.py` | Deterministic builder + seal writer (`manifest.jsonl.gz`, `manifest_sha256.json`) |
| `manifest.jsonl.gz` | Sealed corpus, one JSON record per pair (1,200 records) |
| `manifest_sha256.json` | SHA-256 seal + counts + provenance/split metadata |
| `ablate.py` | Standardized contrast evaluator, paired component bootstrap, permutation test, Holm step-down |
| `test_blast_bench.py` | Unit tests |
| `README.md` | This schema and protocol description |

Provenance: genuine functions are harvested from the local Python 3.13
standard library (`/usr/lib/python3.13`, license `PSF-2.0`), which is clean.
`build_corpus.py` also audits `data/dup_v2` if present and records any
training repository names in the seal. Clone pairs are structured synthetic
Type-1 (exact), Type-2 (variable renaming), Type-3 (statement
insertions/deletions), and Type-4 (semantically equivalent rewrites),
including repetitive and palindromic noise motifs. Hard negatives keep an
identical AST/statement skeleton but change external APIs or operators.

### Split and component independence

There are **240 independent component groups**: **40 `dev`** and **200
`test`** components. Each component is one unique stdlib function identity
(`stdlib:<relative file>:<qualname>`); all derivatives/variants/pairs sharing
that function remain inside the same component. The split is a seeded
permutation of component identities performed before any pair generation or
measurement, so no component, variant, or pair crosses `dev`/`test`. Every
component contributes four positive pairs (`type1`, `type2`, `type3`, `type4`)
and one `hard_negative` pair; the test split has 1,000 pairs / 200 components.

## Manifest JSONL input schema

`manifest.jsonl.gz` is gzip-compressed UTF-8 JSON Lines. Each line is one pair
record (sorted deterministically by split/component/id):

```json
{
  "id": "blast-0000-pos-type1",
  "component": "stdlib:path/to/mod.py:Class.method",
  "component_index": 0,
  "split": "test",
  "label": "positive",
  "family": "type1",
  "clone_type": "type1",
  "trap": null,
  "noise_motif": null,
  "deleted_line": false,
  "left_source": "...UTF-8 Python source...",
  "right_source": "...UTF-8 Python source...",
  "gold_spans": [[120, 245], [121, 246]],
  "left_sha256": "...",
  "right_sha256": "...",
  "source_repo": "cpython-stdlib",
  "source_file": "path/to/mod.py",
  "source_qualname": "Class.method",
  "source_line": 123,
  "license": "PSF-2.0"
}
```

Field semantics:

* `id` — unique pair identifier across the manifest.
* `component` — independent component group; the unit of paired bootstrap
  resampling and permutations. `component_index` is its integer index.
* `split` — `"dev"` or `"test"`. A component appears in exactly one split.
* `label` — `"positive"` (a true clone pair) or `"negative"` (hard negative
  trap).
* `family` / `clone_type` — `"type1"`, `"type2"`, `"type3"`, `"type4"` for
  positives; `"hard_negative"` with `clone_type` `"hard_negative_external_api"`
  or `"hard_negative_operator"` for negatives.
* `trap` — for negatives: `"external_api"` or `"operator"`; otherwise `null`.
* `noise_motif` — `"repetitive"`, `"palindrome"`, or `null`.
* `deleted_line` — whether the Type-3 variant deletes a statement line.
* `left_source`, `right_source` — the two UTF-8 Python sources of the pair.
* `gold_spans` — **exact gold byte spans** `((l0, l1), (r0, r1))` encoded as
  `[[l0, l1], [r0, r1]]`: half-open UTF-8 **byte** intervals into
  `left_source` and `right_source` respectively. For positives they delimit
  the cloned fragment on both sides; for negatives the field is `null`.
  Predicting the exact spans gives IoU `1.0` on both sides.
* `left_sha256` / `right_sha256` — SHA-256 of the UTF-8 source bytes.

## Analyzer prediction JSONL schema

`ablate.py` consumes one JSONL stream per profile (`baseline`,
`two_hit`, `nul_inverse`, `weighted_seeds`, `maximal_repeats`, `combined`).
Records carry all fields below; `profile` is required in a combined multi-
profile file and may be omitted in per-profile files (`<profile>.jsonl` or
`<profile>.jsonl.gz` in a directory):

```json
{
  "id": "blast-0000-pos-type1",
  "profile": "baseline",
  "match": true,
  "left": [120, 245],
  "right": [121, 246],
  "latency_ms": 1.25,
  "memory_bytes": 1048576,
  "saturated": false,
  "truncated": false,
  "timeout": false
}
```

* `id` — must match a manifest record exactly once per profile. Missing,
  duplicate, or invalid-profile records are errors.
* `profile` — one of the six profiles above (see per-profile file rule).
* `match` — boolean top-1 decision: `true` claims a duplicate match,
  `false` claims no match. Must be a JSON boolean.
* `left`, `right` — integer `[lo, hi]` half-open UTF-8 byte spans into the
  pair's `left_source` / `right_source`, required for an exact localization
  when `match` is `true`. Invalid/reversed/negative spans score as non-exact.
* `latency_ms` — nonnegative finite number, per pair.
* `memory_bytes` — nonnegative integer, per pair.
* `saturated`, `truncated`, `timeout` — booleans (default `false`).

## Metrics and statistical gate

For a pair, an **exact localization** requires `match: true` and
`IoU(pred, gold) >= 0.70` on **both** sides, where
`IoU = |intersection| / |union|` over half-open byte intervals. On a hard
negative, only `match: false` is correct; any `match: true` is a false
positive.

* `precision` = exact localizations / predicted positive matches (over all
  pairs, including negatives predicted as matches).
* `recall` = exact localizations / gold positive pairs.
* `span_f1` = `2 * exact / (predicted_positives + gold_positives)`.
* `top1_match_rate` = fraction of all evaluated pairs whose top-1 output is
  correct (exact localization for positives; `match: false` for negatives).
* `p50_latency_ms`, `p95_latency_ms`, memory max/p95, `saturation_rate`,
  `truncation_rate`, `timeout_rate` are reported per profile.

Statistical protocol (test split by default):

1. **Paired component-level bootstrap — 10,000 resamples** by default.
   The same component resampling indices are used for baseline and each
   contrast; resampling recomputes consolidated Span-F1 for both profiles and
   reports the Span-F1 delta CI, ratio, and ratio 95% CI.
2. **Paired component-level permutation test** for Span-F1 gain: under the
   null, baseline/contrast component counts are swapped independently with
   probability `1/2` per component; `p = (1 + #{delta >= observed}) / (N + 1)`.
3. **Holm step-down at 5%** over the five contrasts: sort p-values ascending;
   at rank `i` (1-based, `m = 5`) reject only if
   `p <= 0.05 / (5 - i + 1)`; at the **first failure to reject**, stop and
   declare that contrast and all remaining contrasts not rejected.
4. **Keep rule** — a contrast is kept only when all hold:
   * Holm step-down rejects its null;
   * bootstrap delta lower 95% CI bound `> 0`;
   * contrast precision is not degraded (`precision_contrast >= precision_baseline`);
   * budgets are met: `p95_latency_ms <= 100` (default), max memory `<= 512
     MiB`, saturation rate `<= 1%`, truncation rate `<= 1%`, timeout rate
     `0%`. Budgets are configurable via CLI flags and are identical for every
     contrast.

The JSON report includes baseline/contrast metrics, bootstrap delta and ratio
CIs, permutation p-values, Holm ranks/thresholds/decisions, explicit
`checks`, `kept`/`dropped` lists, `drop_reasons`, and budgets. Dropped
contrasts remain in the report.

## Commands

```sh
cd bench/v3_blast
python3 build_corpus.py                     # deterministic rebuild + seal
python3 -m unittest test_blast_bench.py     # mandatory verification
python3 ablate.py --predictions-dir reports/ --split test --out report.json
python3 ablate.py --predictions reports/all.jsonl --split test --verify-seal
```

`--predictions-dir` accepts a directory containing `<profile>.jsonl[.gz]` for
all six profiles; `--predictions` accepts a combined JSONL file with a
`profile` field. `--max-p95-ms`, `--max-memory-bytes`, `--max-saturation-rate`,
`--max-truncation-rate`, and `--max-timeout-rate` override default budgets.
