# Depth: what each level costs and what it buys

[Français](DEPTH.fr.md) · [Results in full](RESULTS.md) · [Exact payloads](MCP-QUICKSTART.md)

`depth` says how much work sci may do to answer. It works like a thinking budget: the caller says how long it can wait.

- **Depth 0** runs the deterministic core alone. It is the only part that can block a change.
- **Depth 1** adds small networks that read what the core measures. They answer "are these two functions duplicates?" with a probability, and point at the costly line of a function.
- **Depth 2** adds a code encoder that runs on your CPU. sci finds a function by what it means, even rewritten under another name, and shows the existing functions closest to each change.

The verdict (`PASS`, `WARN`, `FAIL`, `UNKNOWN`) never depends on depth. Everything the models add is advice, marked `ML_CALIBRATED` or `G3_VECTOR`.

## The trade-off in one table

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| **Cost** | | | |
| Download | none | {n:size.models_depth1} | {n:size.models_depth2} |
| After an edit: update, search, check (median) | {n:latency.d0.edit} | {n:latency.d1.edit} | {n:latency.d2.edit} |
| Same, 9 times out of 10 under | {n:latency.d0.edit_p90} | {n:latency.d1.edit_p90} | {n:latency.d2.edit_p90} |
| First edit of a session | {n:latency.d0.first} | {n:latency.d1.first} | {n:latency.d2.first} |
| Server memory in a session | {n:latency.d0.memory} | {n:latency.d1.memory} | {n:latency.d2.memory} |
| First index, per 100,000 lines | {n:bench.index_100k} | {n:bench.index_100k} | {n:index.d2.shared} on a shared 4-core server, {n:index.d2.cores8} on 8 dedicated cores |
| Duplicate search over {n:memory.lines} lines: memory | {n:memory.scan_d0} | {n:memory.scan_d1} | {n:memory.scan_d2} |
| **Gain** | | | |
| Agent rewrites of an existing helper recognised as duplicates | {n:bench.d0.duplicating.duplicate} | {n:bench.d1.duplicating.duplicate} | {n:bench.d2.duplicating.duplicate} |
| Helper found in the first 10 from the agent's draft | {n:bench.d0.top10} | {n:bench.d1.top10} | {n:bench.d2.top10} |
| Helper rewritten blind, found in the first 10 | {n:blind.d0.top10} | {n:blind.d1.top10} | {n:blind.d2.top10} |
| Duplicates, strict F1 on the audit split | {n:audit.base.strict_f1} | {n:audit.d1.strict_f1} | {n:audit.d2.strict_f1} |
| Rewritten duplicates, F1 on the audit split | {n:audit.base.type34_f1} | {n:audit.d1.type34_f1} | {n:audit.d2.type34_f1} |

Times are measured with an MCP server already running, as an agent lives it, on a shared 4-core machine with {n:latency.drafts} real agent drafts over three repositories. Protocol and caveats: [RESULTS.md](RESULTS.md).

## Which depth, when

| Situation | Depth | Why |
|---|---|---|
| Continuous integration, only the verdict matters | 0 | Nothing to download, nothing but proofs and bounds. |
| The agent is writing | 1 | Costs {n:latency.d1.extra} more per edit and turns "unknown" into "probable duplicate, p = 0.97, open these two". |
| Before writing a new function | 2 | The search by meaning finds the existing function under another name. |
| Code review of a change | 2 | The agent can wait; the leads are found by meaning as well as by shape. |
| An audit of the whole repository | 1, or 2 on a small repository | At depth 1 a repository of {n:memory.lines} lines is covered in two calls; at depth 2 one call scores {n:memory.scan_d2_scored} of its {n:memory.scan_d2_candidates} candidate pairs in {n:memory.scan_d2_seconds}. |
| A machine with little memory, or a very large repository | 0 or 1 | Depth 2 keeps the encoder in memory ({n:latency.d2.memory} for the server). |

## Setting it

Highest priority first:

1. **Per call.** Any of the eight analysis tools takes `"depth": 0 | 1 | 2`.
   ```json
   {"repo": ".", "head": "WORKTREE", "depth": 2}
   ```
2. **Per machine.** `SCI_DEPTH` in the server's environment. `sci init --client claude --depth 2` writes it into the client's MCP configuration.
3. **Default.** Depth 1 when the models are installed, depth 0 otherwise.

`max_depth` in `.sci-gate.toml` caps all three for a repository, for example `max_depth = 1` in continuous integration.

A requested depth that is not installed falls back to the depth below, and the answer says so in `data.ml.depth` (`requested`, `effective`, `note`). The deterministic answer is never withheld.

## What the agent reads at each depth

| Tool | Depth 1 adds | Depth 2 adds |
|---|---|---|
| `compare_chunks` | `data.ml.p_duplicate` and `is_duplicate`, or `abstained` with its `reason`; `reason.message` says it in a sentence | the same, decided with code vectors; when that model abstains, `data.ml.depth1` gives the depth-1 model's answer beside it, unmerged |
| `check_diff` | `data.ml.probable_duplicates` for the changed functions, summed up in `recommendation` | `data.ml.nearest_existing`: the existing functions closest to each changed function |
| `find_duplicates`, `scan_repo` | `data.ml.probable_duplicates`, production code first, tests counted apart | leads also found by closeness of meaning |
| `find_existing_implementation` | nothing | candidates with `"evidence": "G3_VECTOR"`: closeness of meaning, never a proof |
| `estimate_resource_cost` | `data.ml.cost`: cost classes, an alert when warranted, the costliest line | the same |
| `index_repository`, `update_index` | nothing | `data.ml.vectors`: functions encoded, and whether the index is `complete` |

## Time, in detail

With a server already running (median over {n:latency.drafts} drafts):

| Call after an edit | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| `update_index` | {n:latency.d0.update_index} | {n:latency.d1.update_index} | {n:latency.d2.update_index} |
| `find_existing_implementation` | {n:latency.d0.find_existing_implementation} | {n:latency.d1.find_existing_implementation} | {n:latency.d2.find_existing_implementation} |
| `check_diff` | {n:latency.d0.check_diff} | {n:latency.d1.check_diff} | {n:latency.d2.check_diff} |
| The three together | {n:latency.d0.edit} | {n:latency.d1.edit} | {n:latency.d2.edit} |
| More than depth 0, per changed function | | {n:latency.d1.extra} | {n:latency.d2.extra} |

Three things to know about depth 2:

- **The first index encodes every function once.** It reads the first {n:index.d2.head} tokens of each function, enough to recognise it. On our shared 4-core server, with nothing else running, that takes {n:index.d2.shared} per 100,000 lines over the three benchmark repositories together: {n:index.d2.shared.rich} on rich, {n:index.d2.shared.sqlglot} on sqlglot, and {n:index.d2.shared.peewee} on peewee, whose code holds about twice as many functions per line. On dedicated cores the encoder reads about {n:encoder.tokens_per_second.8} tokens per second with 8 threads and {n:encoder.tokens_per_second.4} with 4: {n:index.d2.cores8} and {n:index.d2.cores4} per 100,000 lines. The index can be interrupted: vectors are cached as they are computed, and the next call continues. From a terminal, `sci index --depth 2` does it, prints its progress each minute and resumes where it stopped.
- **After that, only changed functions are encoded again**, which is why an edit stays interactive.
- **The command line loads the encoder each time it has new code to encode**: {n:bench.d2.update_ms} for one `update-index` after an edit, against {n:bench.d1.update_ms} at depth 1. A call that finds its vectors already stored does not load it ({n:bench.d2.check_ms} for the `check-diff` that follows). The MCP server loads it once, in the background, as soon as it starts. A call that arrives before the encoder is ready waits for it as long as its time budget allows: an edit sent the moment the server starts takes {n:latency.d2.first}, the following ones {n:latency.d2.edit}. Past the budget, sci answers without the encoder and says so (`data.g3.reason` for a search, `data.ml.depth.note` for a check): ask again a few seconds later.

Depth 2, asked for in a call or configured with `SCI_DEPTH`, widens the time budgets: 10 s for the interactive tools, 600 s for the repository-wide ones. A repository-wide scan that runs out of budget returns what it has, marks the answer incomplete, and scores the remaining pairs on the next call.

Below depth 2 the repository-wide tools (`index_repository`, `scan_repo`, `find_duplicates`) have 60 s per call. That is not enough for a large repository. Of {n:budget.scanned} repositories scanned at depth 1 on a shared 4-core machine, {n:budget.scan.repositories} ({n:budget.scan.lines_min} to {n:budget.scan.lines_max} lines of Python) needed {n:budget.scan.seconds_min} to {n:budget.scan.seconds_max} for `scan_repo`: with the default they return a partial answer, marked as such. On the {n:budget.index.repositories} largest ({n:budget.index.lines_min} and {n:budget.index.lines_max} lines) the first index itself took {n:budget.index.seconds_max} and {n:budget.index.seconds_min}, and an index that stops at its budget is not resumed: the next call starts again and stops at the same place. For a repository above roughly 100,000 lines, set the budget in `.sci-gate.toml` at its root (600 s at most):

```toml
version = 1
index_timeout_ms = 600000
```

### How much of each function the index reads

The index ranks a function from its first tokens, its head view. The exact vectors the learned models judge are computed only for the functions a call compares. A shorter head view therefore makes the first index cheaper and leaves more to compute later, for the functions longer than it: when a call compares one of them, and when a whole-repository scan scores their pairs. `SCI_HEAD_TOKENS` sets its length: {n:index.d2.head} by default, 64 to 512. Three lengths were measured on the same drafts and the same shared 4-core server:

| Head view | First index, per 100,000 lines | Helper in the first 10 (first) | Nearest functions name the helper | Blind rewrite in the first 10 (first) |
|---|---|---|---|---|
| 128 tokens (default) | {n:head.128.shared} | {n:head.128.top10} ({n:head.128.top1}) | {n:head.128.names_helper} | {n:head.128.blind_top10} ({n:head.128.blind_top1}) |
| 160 tokens | {n:head.160.shared} | {n:head.160.top10} ({n:head.160.top1}) | {n:head.160.names_helper} | {n:head.160.blind_top10} ({n:head.160.blind_top1}) |
| 256 tokens | {n:head.256.shared} | {n:head.256.top10} ({n:head.256.top1}) | {n:head.256.names_helper} | {n:head.256.blind_top10} ({n:head.256.blind_top1}) |

Times are the slowest run of each length; that server's speed moves by about a tenth from one run to the next. The three lengths find the same helpers within the noise of these small sets. A longer view more often ranks the helper first from an agent's draft and more often names it beside a change; on the blind rewrites the shortest view does best. 128 is the default because it keeps the first index under ten minutes per 100,000 lines on that server with room to spare. What it gives back: the `recommendation` sentence of a check names the existing function less often ({n:head.128.sentence} rewriting drafts, against {n:head.256.sentence} with 256 tokens; the function stays in the list of nearest functions the answer carries), the slowest edits take longer ({n:latency.d2.extra_p90} more than depth 0 nine times out of ten, against {n:head.256.extra_p90} with 256 tokens), and a whole-repository scan scores fewer pairs per call ({n:memory.scan_d2_scored} on sqlglot, against {n:head.256.scan_scored}). On a machine whose cores are its own, the longer view fits: with `SCI_HEAD_TOKENS=256` the same three repositories took {n:index.d2.256.cores4} per 100,000 lines on 4 dedicated cores and {n:index.d2.256.cores8} on 8, encoding alone. There, 256 is the better setting. Each length has its own records in the cache: changing the setting encodes the head views again.

## Memory

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| MCP server during a session of edits | {n:latency.d0.memory} | {n:latency.d1.memory} | {n:latency.d2.memory} |
| `index_repository` on {n:memory.lines} lines | {n:memory.index} | {n:memory.index} | {n:memory.index_d2} |
| `find_duplicates` over the same repository | {n:memory.scan_d0} | {n:memory.scan_d1} | {n:memory.scan_d2} |

Repository-wide scans hold analysed modules in memory. `SCI_MODULE_CACHE_MB` (8 by default) bounds that cache: a smaller value uses less memory and covers fewer pairs per call on a large repository. `SCI_ENCODER_THREADS` sets the encoder's thread count.

## How far to trust a probability

- On the audit split the models are well calibrated: strict precision {n:audit.d1.strict_precision} at depth 1 and {n:audit.d2.strict_precision} at depth 2.
- On real repositories the probability is too optimistic. Reading by hand a sample of the first pairs listed in production code, at depth 1: {n:review.d1.production.dup} were true duplicates, {n:review.d1.production.near} were near (same shape, worth a look) and {n:review.d1.production.no} were unrelated. At depth 2: {n:review.d2.production.dup}, {n:review.d2.production.near} and {n:review.d2.production.no}.
- So read "probable duplicate" as "open these two", not as "delete one". This is also why no learned score can fail a check.
- The models were trained and measured on Python. Other languages get depth 0 whatever is asked.

## The decision rule, set before measuring

Depth 1 and depth 2 were kept or dropped under a rule written before the final measurements:

- **Go**: at least 5 points gained on a key measure, at most 2 s more per function, at most 10 minutes per 100,000 lines.
- **Drop**: less than 2 points gained everywhere, or more than 30 s per function, or a GPU required.
- **Otherwise**: keep the level for the cost side only. That was the case we expected: a gain on locating the costly line and none on duplicates.

### Depth 1: go

- **Gain.** {n:gain.d1.recognised} on agent rewrites recognised as duplicates ({n:bench.d0.duplicating.duplicate} without a model, {n:bench.d1.duplicating.duplicate} at depth 1), and {n:gain.d1.audit_strict_f1} of strict F1 on the audit split. Nothing on search ({n:gain.d1.blind_top10}), as expected: it judges pairs, it does not look for them.
- **Time.** {n:latency.d1.extra} more per changed function, 9 times out of 10 under {n:latency.d1.extra_p90}. The index is the same as at depth 0.
- **Hardware.** No GPU, {n:size.models_depth1} to download.

### Depth 2: go

- **Gain.** {n:gain.d2.helper_top10} on finding the existing function from an agent's draft, {n:gain.d2.blind_top10} on functions rewritten blind, {n:gain.d2.audit_strict_f1} of strict F1 on the audit split.
- **Time per function.** {n:latency.d2.extra} more than depth 0, 9 times out of 10 under {n:latency.d2.extra_p90}: inside the 2 s limit.
- **First index.** {n:index.d2.shared} per 100,000 lines on our shared 4-core server, the slowest machine we measure on, with nothing else running: inside the 10-minute limit. That figure is the three benchmark repositories together, the measure the benchmark defined before any result. One by one: {n:index.d2.shared.rich} on rich, {n:index.d2.shared.sqlglot} on sqlglot, {n:index.d2.shared.peewee} on peewee. On dedicated cores: {n:index.d2.cores8} with 8 and {n:index.d2.cores4} with 4. This verdict was not a go at first: the first builds read 256 tokens of each function and took {n:head.256.shared} per 100,000 lines on the shared server. Reading {n:index.d2.head} finds the same functions ([table](#how-much-of-each-function-the-index-reads)) and became the default. The first index is paid once and can be interrupted and continued.
- **Where the limit is still missed.** Code as dense as peewee's on a machine as slow as that server: {n:index.d2.shared.peewee} per 100,000 lines. Depth 2 is never the default, and on such a pair the answer is depth 1 or a shorter head view.
- **Hardware.** No GPU. {n:size.models_depth2} to download and {n:latency.d2.memory} of memory for the server.

### What does not count as a gain

The learned cost model passes the audit rule, and on real changes it flags {n:bench.d1.costly_ml} costly drafts where the core's own bounds flag {n:bench.d1.costly_flagged}. It ships as advice (cost classes, costly line of a function) and is not a reason for either verdict.

On `compare_chunks`, depth 2 does not recognise more agent rewrites than depth 1 ({n:bench.d2.duplicating.duplicate} against {n:bench.d1.duplicating.duplicate}): its model abstains more often. For {n:bench.d2.duplicating.depth1} of those abstentions the depth-1 model answers "duplicate", and sci shows that answer beside the abstention. The gain of depth 2 is in search and in the nearest existing functions of a change, not in that answer.
