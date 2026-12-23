# V3 proof and routing holdout

Use Python 3.13 from this directory. The audit and scorer need only the standard
library. Check the compressed files against the versioned manifest before use.

```sh
python3 eval_proof.py --verify-corpus
python3 -m unittest test_proof_bench.py
python3 eval_proof.py analyzer.jsonl
python3 eval_proof.py --router predictions.jsonl
```

All files contain one JSON object per line. A prediction file may also be
piped into stdin. Keep this directory out of training and model selection.
For blind evaluation, pass only source text and the relevant type contract
to the analyzer. The driver should retain IDs, shuffle cases, strip labels,
templates and inputs, and attach IDs again when collecting answers. IDs
and row order encode information about the test strata.

## Coverage

`coverage_10k.jsonl.gz` freezes 10,000 functions before analysis. Fields are
`id`, `repo`, `module`, `component_id`, `size`, `idiom`, `source` and, for
stdlib, the original one-based `line`. Count all rows, including parse errors,
timeouts, missing context, unsupported syntax and unsupported operations.

* 8,000 functions and methods come from 355 modules under Debian's
  `/usr/lib/python3.13` (Python 3.13.5). The included PSF license and notices
  are in `PSF-LICENSE.txt`. Extraction retains decorators and docstrings,
  uses AST unparsing to normalize formatting and remove comments, and
  omits surrounding code. Methods can refer to their original context.
  Nested functions stay inside their enclosing function. Selection deduplicates
  ASTs ignoring entry name, decorators and docstring, then samples by size
  and round-robin across module and idiom, ordered by source SHA-256.
  The component is the original module SHA-256.
* 2,000 original examples cover ten idioms including MAP, FILTER, FOLD_ADD,
  ANY and ALL. Each of 100 operation/idiom families forms one component,
  with 20 live parameter choices. These examples are synthetic. Module names
  and the local repo key identify the generator families.
* Sizes count original function lines, excluding decorators, or generated
  lines. Short is 1–5, medium 6–20, long 21 or more. Idioms are strata,
  not proof annotations. See `coverage_builder.py` for precedence.
* The builder reads a checkpointed V2 component registry in immutable mode.
  It rejects overlapping repo tokens and excludes component and SHA-256
  matches against all splits, including source and stdlib module blobs.
  The manifest records the exact registry digest and population. This check
  covers that snapshot only and does not detect every semantic clone.

Return one row per coverage ID with all four modes. This example represents
an unsupported function for the first two modes.

```json
{"id":"c00000","v2":{"all_outputs":false,"replayed":false,"closed":false,"local_regions":0},"+lift":{"all_outputs":false,"replayed":false,"closed":false,"local_regions":1},"+world":{"all_outputs":true,"replayed":true,"closed":true,"local_regions":0},"combined":{"all_outputs":true,"replayed":true,"closed":true,"local_regions":1}}
```

A whole function counts only when the analyzer reports all observable outputs
modeled, witnesses replayed and no open conditions or assumptions. The scorer
trusts these booleans. Local regions are counted separately. The combined
rate must reach 65%. Each mode reports the 75% stretch indicator and a paired
95% percentile bootstrap interval. Each of 2,000 draws (seed 138) samples
455 components with replacement and recomputes the ratio of function counts.

## Equivalence

`negatives_100k.jsonl.gz` and `positives.jsonl.gz` use `id`, `template`,
`left`, `right` and `inputs`. Each source defines `check(x)`. Inputs are
lists of positional argument lists. The string "NaN" denotes a float NaN.
Negatives also have a `category`. Each of boundary, sign, float, alias,
exception, order, mutation and opaque has five templates with 2,500 live
constant instantiations each. Distinctness means unordered pairs of Python
ASTs normalized for entry name and formatting, retaining literal values.
The 100,000 cases share 40 structures and should not be treated as 100,000
independent transformation families.

Positives use exact built-in integers or finite built-in lists of integers,
standard builtins and no overloaded operations. Map and filter preserve order,
sum uses integer addition, and any/all stop at the same predicate result.
The other identities use integer distributivity, local renaming or complementary
integer comparisons. Four executions per pair supplement those constructions.
Finite replay alone cannot establish general equivalence.

Include one combined verdict per pair alongside coverage in the analyzer stream.

```json
{"id":"n000000","verdict":"Different"}
{"id":"p0000","verdict":"Equal"}
```

Use Equal only after unconditional proof and replay, Different only with a
witness, and Unknown for abstention. Any Equal on a negative immediately
exits 1. Incomplete, duplicate or invalid predictions and a missed coverage
gate also exit 1. The scorer reports positive recall and positive and negative
abstentions separately. No production analyzer results are bundled.

## Optional routing

`router_20k.jsonl.gz` reserves 20,000 distinct exploratory pairs and adds
`label` and `equivalent` to the pair schema. The reference scheduling policy
assigns 10,000 bounded straight-line integer cases to Now, 5,000 sequence
cases to Later and 5,000 opaque effect cases to SkipAdvisory. These are
policy labels by construction, independent of solver timing. Equivalent
cases have integer identities or matching finite sequence computations.
The offline oracle replays every pair. No prediction can prove equality.
Only advisory exploration may skip, yielding Unknown. Explicit proofs and
potential blockers must always run verification. Fall back to deterministic
routing on model errors or drift.

Provide a separate stream of warm measurements including extraction and
inference at fixed budget.

```json
{"id":"r00000","label":"Now","elapsed_ms":1.2}
```

The confusion matrix uses expected rows and predicted columns. Provable
recall measures retention of constructed equivalents in Now or Later. The
enable recommendation requires 100% retention, ≥99.5% agreement and warm
nearest-rank p95 below 3 ms. Low scores disable the recommendation without
failing the proof gate.

## Rebuilding and replay

From a disposable checkout with identical stdlib and registry snapshots,
run the following commands. Rebuilding replaces all four files and the
manifest. Use the existing sealed files for scoring.

```sh
python3 -B build.py /path/to/component_registry.sqlite
python3 eval_proof.py --verify-corpus
```

The builder streams only generated pairs to the pinned Docker image with
the isolation flags in the manifest, no mounts and automatic removal.
`oracle.py` imports no generator code. It runs each side in a fresh scope
with copied arguments, observes typed results including exact float bits,
exception type and arguments, input mutation, output and ordered callback
events. The callbacks f and g log and return their input, p logs and tests
positivity, and stream is an in-memory text sink. Unexpected exceptions or
any mismatch abort the build. Coverage is never executed. The manifest
records the oracle program digest, transcript digest, runtime, counts and
compressed SHA-256 values. The offline audit checks digests, counts, strata,
IDs, witness counts and pair uniqueness without executing code from the files.
