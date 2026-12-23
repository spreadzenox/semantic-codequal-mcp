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
| Download | none | 3.4 MB | 513 MB |
| After an edit: update, search, check (median) | 473 ms | 609 ms | 1.44 s |
| Same, 9 times out of 10 under | 855 ms | 958 ms | 2.23 s |
| First edit of a session | 914 ms | 966 ms | 6.63 s |
| Server memory in a session | 133 MB | 169 MB | 1.7 GB |
| First index, per 100,000 lines | 11.1 s | 11.1 s | 8 min 07 s on a shared 4-core server, 2 min 52 s on 8 dedicated cores |
| Duplicate search over 170,409 lines: memory | 2.6 GB | 2.6 GB | 4.2 GB |
| **Gain** | | | |
| Agent rewrites of an existing helper recognised as duplicates | 0 of 45 | 28 of 45 | 25 of 45 |
| Helper found in the first 10 from the agent's draft | 11 of 68 | 11 of 68 | 68 of 68 |
| Helper rewritten blind, found in the first 10 | 12 of 50 | 12 of 50 | 48 of 50 |
| Duplicates, strict F1 on the audit split | 0.29 | 0.64 | 0.90 |
| Rewritten duplicates, F1 on the audit split | 0.20 | 0.29 | 0.85 |

Times are measured with an MCP server already running, as an agent lives it, on a shared 4-core machine with 68 real agent drafts over three repositories. Protocol and caveats: [RESULTS.md](RESULTS.md).

## Which depth, when

| Situation | Depth | Why |
|---|---|---|
| Continuous integration, only the verdict matters | 0 | Nothing to download, nothing but proofs and bounds. |
| The agent is writing | 1 | Costs 129 ms more per edit and turns "unknown" into "probable duplicate, p = 0.97, open these two". |
| Before writing a new function | 2 | The search by meaning finds the existing function under another name. |
| Code review of a change | 2 | The agent can wait; the leads are found by meaning as well as by shape. |
| An audit of the whole repository | 1, or 2 on a small repository | At depth 1 a repository of 170,409 lines is covered in two calls; at depth 2 one call scores 1,824 of its 7,230 candidate pairs in 9 min 14 s. |
| A machine with little memory, or a very large repository | 0 or 1 | Depth 2 keeps the encoder in memory (1.7 GB for the server). |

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

With a server already running (median over 68 drafts):

| Call after an edit | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| `update_index` | 282 ms | 311 ms | 794 ms |
| `find_existing_implementation` | 64 ms | 97 ms | 184 ms |
| `check_diff` | 138 ms | 198 ms | 374 ms |
| The three together | 473 ms | 609 ms | 1.44 s |
| More than depth 0, per changed function | | 129 ms | 836 ms |

Three things to know about depth 2:

- **The first index encodes every function once.** It reads the first 128 tokens of each function, enough to recognise it. On our shared 4-core server, with nothing else running, that takes 8 min 07 s per 100,000 lines over the three benchmark repositories together: 6 min 20 s on rich, 6 min 52 s on sqlglot, and 12 min 37 s on peewee, whose code holds about twice as many functions per line. On dedicated cores the encoder reads about 2,366 tokens per second with 8 threads and 1,242 with 4: 2 min 52 s and 5 min 28 s per 100,000 lines. The index can be interrupted: vectors are cached as they are computed, and the next call continues. From a terminal, `sci index --depth 2` does it, prints its progress each minute and resumes where it stopped.
- **After that, only changed functions are encoded again**, which is why an edit stays interactive.
- **The command line loads the encoder each time it has new code to encode**: 4.74 s for one `update-index` after an edit, against 591 ms at depth 1. A call that finds its vectors already stored does not load it (954 ms for the `check-diff` that follows). The MCP server loads it once, in the background, as soon as it starts. A call that arrives before the encoder is ready waits for it as long as its time budget allows: an edit sent the moment the server starts takes 6.63 s, the following ones 1.44 s. Past the budget, sci answers without the encoder and says so (`data.g3.reason` for a search, `data.ml.depth.note` for a check): ask again a few seconds later.

Depth 2, asked for in a call or configured with `SCI_DEPTH`, widens the time budgets: 10 s for the interactive tools, 600 s for the repository-wide ones. A repository-wide scan that runs out of budget returns what it has, marks the answer incomplete, and scores the remaining pairs on the next call.

Below depth 2 the repository-wide tools (`index_repository`, `scan_repo`, `find_duplicates`) have 60 s per call. That is not enough for a large repository. Of 51 repositories scanned at depth 1 on a shared 4-core machine, 9 (96,210 to 203,756 lines of Python) needed 61 s to 241 s for `scan_repo`: with the default they return a partial answer, marked as such. On the 2 largest (244,992 and 341,620 lines) the first index itself took 71 s and 67 s, and an index that stops at its budget is not resumed: the next call starts again and stops at the same place. For a repository above roughly 100,000 lines, set the budget in `.sci-gate.toml` at its root (600 s at most):

```toml
version = 1
index_timeout_ms = 600000
```

### How much of each function the index reads

The index ranks a function from its first tokens, its head view. The exact vectors the learned models judge are computed only for the functions a call compares. A shorter head view therefore makes the first index cheaper and leaves more to compute later, for the functions longer than it: when a call compares one of them, and when a whole-repository scan scores their pairs. `SCI_HEAD_TOKENS` sets its length: 128 by default, 64 to 512. Three lengths were measured on the same drafts and the same shared 4-core server:

| Head view | First index, per 100,000 lines | Helper in the first 10 (first) | Nearest functions name the helper | Blind rewrite in the first 10 (first) |
|---|---|---|---|---|
| 128 tokens (default) | 8 min 44 s | 68 of 68 (48 of 68) | 32 of 45 | 50 of 50 (47 of 50) |
| 160 tokens | 9 min 47 s | 67 of 68 (54 of 68) | 37 of 45 | 48 of 50 (44 of 50) |
| 256 tokens | 13 min 27 s | 68 of 68 (56 of 68) | 37 of 45 | 49 of 50 (45 of 50) |

Times are the slowest run of each length; that server's speed moves by about a tenth from one run to the next. The three lengths find the same helpers within the noise of these small sets. A longer view more often ranks the helper first from an agent's draft and more often names it beside a change; on the blind rewrites the shortest view does best. 128 is the default because it keeps the first index under ten minutes per 100,000 lines on that server with room to spare. What it gives back: the `recommendation` sentence of a check names the existing function less often (20 of 45 rewriting drafts, against 29 of 45 with 256 tokens; the function stays in the list of nearest functions the answer carries), the slowest edits take longer (1.62 s more than depth 0 nine times out of ten, against 1.16 s with 256 tokens), and a whole-repository scan scores fewer pairs per call (1,824 on sqlglot, against 3,984). On a machine whose cores are its own, the longer view fits: with `SCI_HEAD_TOKENS=256` the same three repositories took 7 min 26 s per 100,000 lines on 4 dedicated cores and 3 min 54 s on 8, encoding alone. There, 256 is the better setting. Each length has its own records in the cache: changing the setting encodes the head views again.

## Memory

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| MCP server during a session of edits | 133 MB | 169 MB | 1.7 GB |
| `index_repository` on 170,409 lines | 711 MB | 711 MB | 2.2 GB |
| `find_duplicates` over the same repository | 2.6 GB | 2.6 GB | 4.2 GB |

Repository-wide scans hold analysed modules in memory. `SCI_MODULE_CACHE_MB` (8 by default) bounds that cache: a smaller value uses less memory and covers fewer pairs per call on a large repository. `SCI_ENCODER_THREADS` sets the encoder's thread count.

## How far to trust a probability

- On the audit split the models are well calibrated: strict precision 1.00 at depth 1 and 0.99 at depth 2.
- On real repositories the probability is too optimistic. Reading by hand a sample of the first pairs listed in production code, at depth 1: 4 of 30 were true duplicates, 19 of 30 were near (same shape, worth a look) and 7 of 30 were unrelated. At depth 2: 5 of 30, 12 of 30 and 13 of 30.
- So read "probable duplicate" as "open these two", not as "delete one". This is also why no learned score can fail a check.
- The models were trained and measured on Python. Other languages get depth 0 whatever is asked.

## The decision rule, set before measuring

Depth 1 and depth 2 were kept or dropped under a rule written before the final measurements:

- **Go**: at least 5 points gained on a key measure, at most 2 s more per function, at most 10 minutes per 100,000 lines.
- **Drop**: less than 2 points gained everywhere, or more than 30 s per function, or a GPU required.
- **Otherwise**: keep the level for the cost side only. That was the case we expected: a gain on locating the costly line and none on duplicates.

### Depth 1: go

- **Gain.** +62 points on agent rewrites recognised as duplicates (0 of 45 without a model, 28 of 45 at depth 1), and +35 points of strict F1 on the audit split. Nothing on search (+0 points), as expected: it judges pairs, it does not look for them.
- **Time.** 129 ms more per changed function, 9 times out of 10 under 200 ms. The index is the same as at depth 0.
- **Hardware.** No GPU, 3.4 MB to download.

### Depth 2: go

- **Gain.** +84 points on finding the existing function from an agent's draft, +72 points on functions rewritten blind, +61 points of strict F1 on the audit split.
- **Time per function.** 836 ms more than depth 0, 9 times out of 10 under 1.62 s: inside the 2 s limit.
- **First index.** 8 min 07 s per 100,000 lines on our shared 4-core server, the slowest machine we measure on, with nothing else running: inside the 10-minute limit. That figure is the three benchmark repositories together, the measure the benchmark defined before any result. One by one: 6 min 20 s on rich, 6 min 52 s on sqlglot, 12 min 37 s on peewee. On dedicated cores: 2 min 52 s with 8 and 5 min 28 s with 4. This verdict was not a go at first: the first builds read 256 tokens of each function and took 13 min 27 s per 100,000 lines on the shared server. Reading 128 finds the same functions ([table](#how-much-of-each-function-the-index-reads)) and became the default. The first index is paid once and can be interrupted and continued.
- **Where the limit is still missed.** Code as dense as peewee's on a machine as slow as that server: 12 min 37 s per 100,000 lines. Depth 2 is never the default, and on such a pair the answer is depth 1 or a shorter head view.
- **Hardware.** No GPU. 513 MB to download and 1.7 GB of memory for the server.

### What does not count as a gain

The learned cost model passes the audit rule, and on real changes it flags 0 of 5 costly drafts where the core's own bounds flag 3 of 5. It ships as advice (cost classes, costly line of a function) and is not a reason for either verdict.

On `compare_chunks`, depth 2 does not recognise more agent rewrites than depth 1 (25 of 45 against 28 of 45): its model abstains more often. For 9 of 45 of those abstentions the depth-1 model answers "duplicate", and sci shows that answer beside the abstention. The gain of depth 2 is in search and in the nearest existing functions of a change, not in that answer.
