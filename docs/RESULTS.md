# Results of v3.2.0: what the learned models add to the deterministic core

[Depth levels](DEPTH.md) · [What went wrong on the way](#what-went-wrong-on-the-way)

Every figure here is read from a report in [`docs/research/data/v3.2`](research/data/v3.2) by `site-next/collect.py`. Nothing is typed by hand. The reports are produced by the scripts of [`bench/depth_eval`](../bench/depth_eval), which the last section shows how to run again.

Seven sets of measurements, from the most controlled to the closest to real use:

1. [The audit split](#1-the-audit-split): held-out benchmark data, the rule for shipping a depth.
2. [Real repositories](#2-real-repositories-agent-drafts): changes written by agents on sqlglot, rich and peewee.
3. [Hand review](#3-probable-duplicates-read-by-hand): what "probable duplicate" is worth on whole repositories.
4. [Live agents](#4-live-agents): an agent doing the same tasks with v3.1 and with v3.2.
5. [Fifty small repositories](#5-fifty-small-repositories-read-finding-by-finding): the top findings on code the author had never seen, read one by one.
6. [The installation, rehearsed, then run for real](#6-the-installation-rehearsed-then-run-for-real): from the install command to an agent's first answer, on three repositories, and the released executable against the measured one.
7. [The GitHub Action, on pull requests](#7-the-github-action-on-pull-requests): what it answers on hosted Linux and macOS runners, and the two defects that trial found.

Then [time and memory](#time-and-memory), [what went wrong](#what-went-wrong-on-the-way), [limits](#limits) and [how to reproduce](#reproduce).

Which binary: section 2, the times, the memory figures, section 4 and the rehearsal of section 6 were measured on one build, made on our server from the sources of the release and called the measured build below. The executables attached to the release are built by GitHub from the same sources: the real installation of section 6 and section 7 used those, and section 6 compares the two. Section 5 was measured on an earlier build, at depth 1; the engine changes since are the length of the head view, which only depth 2 uses, and the first-use changes that section 6 led to (how an index is reused, which files the rules written by `sci init` select), which do not change what a call answers on a revision that is indexed. The lists read by hand in section 3 were collected on an earlier build; the engine changes since then are the background loading of the encoder, found with the live agents, two texts shown to the agent, five costly-code patterns that are no longer raised, the first-use changes and, for the depth-2 list, the length of the head view, which changes which pairs a scan reaches first.

## 1. The audit split

**Rule, set before looking:** the core with models must strictly beat the core alone on every measure below, on a split that training never saw. A depth that fails one measure is not shipped.

| Audit split | No model | Depth 1 | Depth 2 | Examples |
|---|---|---|---|---|
| Duplicates, strict F1 | 0.29 | 0.64 | 0.90 | 2,532 pairs |
| Rewritten duplicates (types 3 and 4), F1 | 0.20 | 0.29 | 0.85 | |
| Duplicated lines inside a function, F1 | 0.57 | 0.96 | 0.97 | |
| Existing function found in the first 10 | 0.60 | 1.00 | 1.00 | 40 queries |
| Costly functions flagged, F1 | 0.00 | 0.74 | 0.72 | 1,829 functions |
| Costly line named first | 0.05 | 0.96 | 0.96 | 1,111 functions |

Precision and recall behind the F1 figures:

| | Depth 1 | Depth 2 |
|---|---|---|
| Duplicates: precision / recall | 1.00 / 0.47 | 0.99 / 0.83 |
| Costly functions: precision / recall | 1.00 / 0.58 | 1.00 / 0.56 |
| False cost alerts on already optimal functions | 0 of 1,120 | 0 of 1,120 |

"No model" is the deterministic core used as a classifier: a pair is a duplicate when the core aligns it above its own threshold, a function is costly when its bound says so.

Read this table with four caveats:

- **The data is easier than real code.** The pairs come from clone benchmarks. The costly functions are built from known patterns, with labels that follow from the construction.
- **"Found in the first 10" rests on 40 queries.** Both depths reach 1.00; the figure cannot tell them apart.
- **The split was opened three times.** Once for the first campaign, then twice for the second: the first depth-1 candidate failed (it flagged no costly function at all, F1 0.00) and was replaced by a second one, audited in turn. Each opening wears the split a little. The reports of both candidates are in the data directory.
- **Two checks fixed earlier were not met** and are recorded as such in the reports: the stricter thresholds set before the first campaign (`preregistered_gates_passed: false`), and the absence of drift between training and audit data (`drift_free: false`). The rule above replaced those thresholds, by a decision of the project's owner, before the second campaign.

A last split, the test split, was never opened. It stays available for an independent check.

## 2. Real repositories, agent drafts

Three Python repositories pinned by commit: sqlglot, rich and peewee, 290,253 lines of Python. The drafts are the distinct changes that agents wrote in an earlier benchmark of this project, for tasks where a function of the repository already does the job, plus the reference and naive solutions of each task: 68 drafts, of which 45 rewrite the existing function and 23 call it as they should.

Each draft is written into a fresh clone, then sci is asked three questions.

**"Are these two functions duplicates?"** (`compare_chunks`, the draft against the function it rewrites)

| On the 45 rewrites | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Answers "duplicate" | 0 of 45 | 28 of 45 | 25 of 45 |
| Answers "not a duplicate" (wrongly) | 0 of 45 | 7 of 45 | 2 of 45 |
| Gives no answer | 45 of 45 | 10 of 45 | 18 of 45 |
| … of which: depth 2 abstains, the depth-1 model answers "duplicate" beside it | | | 9 of 45 |

| On the 23 correct drafts | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Answers "duplicate" (wrongly) | 0 of 23 | 4 of 23 | 3 of 23 |
| Answers "not a duplicate" | 0 of 23 | 2 of 23 | 2 of 23 |
| Gives no answer | 23 of 23 | 17 of 23 | 18 of 23 |
| … of which: depth 2 abstains, the depth-1 model answers "duplicate" beside it (wrongly) | | | 4 of 23 |

A correct draft calls the existing function; compared with it, it is a thin wrapper, and a "duplicate" answer there is a false alarm.

The two models do not fail on the same pairs. The depth-2 model abstains on rewrites that the depth-1 model recognises, and the reverse. At depth 2, sci therefore gives the depth-1 answer beside an abstention (`data.ml.depth1`) and says so in its sentence, without merging the two into one verdict: merged, depth 2 would recognise more rewrites and raise more false alarms, in the proportions the two "of which" lines show.

**"Is there already a function for this?"** (`find_existing_implementation`, rank of the expected function)

| Over the 68 drafts | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| First | 11 of 68 | 11 of 68 | 48 of 68 |
| In the first 5 | 11 of 68 | 11 of 68 | 68 of 68 |
| In the first 10 | 11 of 68 | 11 of 68 | 68 of 68 |

Depth 1 does not change search: it judges pairs, it does not look for them. The encoder of depth 2 is what finds a function by its meaning.

The drafts above were written by agents that could read the repository, so they often borrow its names. A harder version: 50 helpers written again by a model that was given only a description of the need and never saw the original.

| Blind rewrites | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| First | 9 of 50 | 9 of 50 | 45 of 50 |
| In the first 5 | 11 of 50 | 11 of 50 | 47 of 50 |
| In the first 10 | 12 of 50 | 12 of 50 | 48 of 50 |

Each of these calls is a new process that loads the encoder before it answers. On the shared server, short of memory, that loading sometimes takes more than the 8 seconds a call waits: the answer then lists nothing, says the encoder was still loading, and is counted as a miss. In this run it happened to 2 of the blind searches, one after the other on rich, and to none of the searches from a draft. The blind searches were run again later the same day with nothing changed: none came back empty, and the helper was first for 47 of 50, in the first 5 for 49 of 50 and in the first 10 for 50 of 50 (`blind_again.json`). The table keeps the first run. A server that stays up loads the encoder once (section 4 and the times below are measured that way).

**"Is this change acceptable?"** (`check_diff`)

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Rewrites: the existing function is named as a probable duplicate | 0 of 45 | 3 of 45 | 8 of 45 |
| Rewrites: the existing function is shown among the nearest | 0 of 45 | 0 of 45 | 32 of 45 |
| Correct drafts: a lead is offered all the same | 0 of 23 | 0 of 23 | 7 of 23 |
| Control drafts (nothing to find): a lead is offered | 0 of 34 | 0 of 34 | 3 of 34 |
| Verdicts, PASS / WARN / FAIL / UNKNOWN | 144 / 9 / 2 / 0 | 144 / 9 / 2 / 0 | 144 / 9 / 2 / 0 |

The verdict line is the same at every depth by construction: the models add advice, they do not vote.

**Cost.** The same benchmark holds drafts that add a costly loop or a query in a loop.

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Costly drafts flagged by the core's verdict | 3 of 5 | 3 of 5 | 3 of 5 |
| Costly drafts with an alert from the cost model | 0 of 5 | 0 of 5 | 0 of 5 |
| Functions for which the cost model gives an answer | 0 of 87 | 87 of 87 | 87 of 87 |

On the audit split the cost model is strong. On these real changes it adds almost nothing to the core. It is shipped because it is not wrong when it speaks (no false alert on the audit's optimal functions), and because naming the costly line of a function whose bound is opaque helps a reader. The gain measured on real code comes from duplicates.

## 3. Probable duplicates, read by hand

`find_duplicates` was run over the three whole repositories at depth 1 and depth 2. The answer lists at most 100 pairs per repository, production code first. For each depth and each repository, pairs were drawn at random from that list and read one by one. Three labels: **duplicate** (same job, one should go), **near** (same shape or same family, worth opening, not always worth merging), **unrelated**.

| Production code | Depth 1 | Depth 2 |
|---|---|---|
| Pairs read | 30 | 30 |
| Duplicate | 4 of 30 | 5 of 30 |
| Near | 19 of 30 | 12 of 30 |
| Unrelated | 7 of 30 | 13 of 30 |
| Worth opening (duplicate or near) | 77 % | 57 % |

What this says:

- **The announced probability is too optimistic on real code.** Nearly all of these pairs were announced above 0.99. The model was calibrated on benchmark clones, where a high score means "the same function"; in a real repository it more often means "the same shape".
- **As a list of things to open, it is useful**; as a list of things to delete, it is not.
- **The order matters more than the score.** The list starts with the pairs whose two functions name the same things (`symbol_agreement` of 0.8 or more), largest first. Read apart, the two groups do not have the same worth:

| Production code, worth opening | Depth 1 | Depth 2 |
|---|---|---|
| Pairs that name the same things | 15 of 15 | 11 of 12 |
| The other pairs | 8 of 15 | 6 of 18 |

  True duplicates: 3 of 15 and 5 of 12 in the first group, 1 of 15 and 0 of 18 in the second. The draw is random over the first 100 pairs of each list, so it reads the tail as much as the head: an agent that opens the first pairs sees the first group. The answer's reading note says so.
- **The labels come from the author's side** (pairs read one by one with an AI assistant), not from a third party, and the samples are small.

Tests are listed apart: test functions resemble each other by construction, and reporting them with production code buried the useful pairs.

## 4. Live agents

An agent (deepseek-v4.1-flash-fast, driven by opencode) gets a task in a clone of sqlglot, rich or peewee, with sci's MCP tools and the instruction to use them. Twelve tasks: five where the repository already has the function to write, four where the obvious solution is costly (a query or a scan inside a loop), three controls with nothing to find. Each task runs twice per arm. Only what sci answers changes between arms: the deterministic v3.1 binary, then v3.2 at depth 1 and at depth 2. That makes 72 trials, and the whole set was run twice on the measured build, one run after the other: 144 trials. The same set had been run four times before: twice on the build that preceded it, which gave the same answers on an indexed repository but did not yet send the agent instructions when it connected, and twice on the two builds before that, whose index read 256 tokens of each function. Those are the last rows of the table.

| | v3.1 | Depth 1 | Depth 2 |
|---|---|---|---|
| Task tests passed | 48 of 48 | 48 of 48 | 48 of 48 |
| Existing function reused, first run | 7 of 10 | 5 of 10 | 9 of 10 |
| Existing function reused, second run | 6 of 10 | 6 of 10 | 10 of 10 |
| **Existing function reused, both runs** | 13 of 20 | 11 of 20 | 19 of 20 |
| Existing function reused, the two runs on the previous build | 13 of 20 | 11 of 20 | 18 of 20 |
| Existing function reused, the two earlier runs (256-token index) | 14 of 20 | 14 of 20 | 19 of 20 |
| Existing function reused, the six runs | 40 of 60 | 36 of 60 | 56 of 60 |
| Duplicates left in the repository, both runs | 7 | 9 | 1 |
| Costly constructs added | 0 | 0 | 0 |
| Trials where the agent read a probability | 0 of 48 | 0 of 48 | 8 of 48 |
| Trials where the agent read a recommendation sentence | 0 of 48 | 0 of 48 | 6 of 48 |
| Trials where the agent set `depth` itself | 0 of 48 | 2 of 48 | 1 of 48 |
| Calls that ran out of time | 0 | 0 | 0 |
| Time spent inside sci per trial, median (second run) | 676 ms | 916 ms | 1.93 s |
| Length of a trial, median (second run) | 44 s | 39 s | 35 s |

How to read it:

- **Every patch passes its tests in every arm.** The difference is in what the patch leaves behind.
- **Depth 2 is what changes the outcome: 19 of 20 against 13 of 20.** Its search by meaning lists the existing helper in 17 of 20 reuse trials, first or second in 16 of 20, and in 2 more it lists the private function that helper wraps, a few lines above it in the same file; the core's search lists the helper for two of the five tasks. In every trial but one the agent calls the helper from its first version. In that one the search had listed the helper first, the agent wrote its own function all the same, `check_diff` passed, and the agent kept it: the one duplicate depth 2 left.
- **The `recommendation` sentence changed no outcome.** It reached the agent in 6 trials of the depth-2 arm. Once it named the helper, in the trial just described: the verdict was a pass, the sentence says of itself that it is advisory, and the agent left its duplicate. Once it reached an agent whose function already called the helper: `check_diff` compares a new function with its three nearest, the helper was not among them (the private function it wraps was), so the sentence said the function called none of them and named another. Four times it came on one cost task, where it pointed to a related method. A probable duplicate named under a passing verdict is easy to pass over; whether that case should be a warning is left open (see [Limits](#limits)).
- **Neither the shorter head view nor the instructions the server now sends changed the outcome that can be seen here.** With a 256-token index, depth 2 reused the helper in 19 of 20 trials; with the 128-token index, in 18 of 20 on the previous build and 19 of 20 on the measured one. Over the six runs: 56 of 60 at depth 2, 36 of 60 at depth 1, 40 of 60 with the core alone.
- **Depth 1 shows no effect of its own here: 11 of 20, against 13 of 20 for the core alone.** The agent never read a probability at depth 1 (0 of 48): when it reused the helper there was no pair to score, and when it did not, the rewrite shared neither names nor shape with the helper, so the pair was never proposed to the model. Run by run, with the same answers from sci, depth 1 scored 9, 5, 5, 6, 5, 6 of 10 and the core alone 7, 7, 6, 7, 7, 6: that spread is the agent's own variation, and it is the size of what ten trials cannot see. What depth 1 adds is measured in section 2, on pairs it is asked about.
- **No task separates the arms cleanly.** The reuse tasks solved in every trial of every arm number 2 of 5; on the others the agent sometimes finds the helper by reading the repository and sometimes does not.
- **No abstention was shown to an agent** in these trials: no agent called `compare_chunks`, the tool that abstains. A separate, directed probe checks that path (below). No agent added a costly construct in any arm either, so the trials say nothing about cost.
- **The cost in time is small next to the agent's own.** A trial lasts 44 s, 39 s and 35 s at the median; sci accounts for 676 ms, 916 ms and 1.93 s of it. The 144 trials cost 0.06 $ of model calls.

Limits: one agent model, twelve tasks written by the author, four trials per task and arm. Each patch is judged on a clean checkout by oracles the agent never sees: the task's tests, whether the patch calls the existing helper or carries a second implementation of it, whether it adds the costly construct. The trials tell whether the learned answer reaches the agent and whether the agent acts on it. They do not measure how often this happens in someone else's repository. One trial of the first run was run a second time, alone, after the campaign: at depth 1 the agent program had exited before its first model call, with no patch and no call to sci, and counting it would have charged that arm with a failure that was not its own. Both attempts are in `measurements.json` (`agent_trial_run_again`). In three trials the agent passed `depth` itself: twice the level its server already had, and once depth 2 from the depth-1 arm, for one call that the server served at depth 2 because the encoder is installed on the machine; that trial did not reuse the helper.

Reproduce: `python3 bench/depth_eval/agent_ab.py --model <provider/model> --v31 <v3.1 binary> --sci <sci> --models <dir> --out <dir>` (needs `opencode` and a model key).

### Does an abstention reach the agent?

A directed probe, because the free trials never met one. The agent is given a pending change on which the benchmark knows the model abstains, and is told to call `compare_chunks` on the new function and the existing one, then to report three lines: verdict, probability, reason. 12 trials, six per depth, on drafts of the three repositories.

| | Depth 1 | Depth 2 | Both |
|---|---|---|---|
| The tool abstained, as received by the agent over MCP | 6 of 6 | 6 of 6 | 12 of 12 |
| The agent answered "undetermined" | 6 of 6 | 6 of 6 | 12 of 12 |
| The agent repeated the tool's reason | 6 of 6 | 6 of 6 | 12 of 12 |

The 2 reasons the models give were both met: "the resolution views disagree on the direction of the verdict", and "duplicate probability 0.895 is between the guaranteed bounds 0.024 and 0.976". In the second case the agent also reported the probability, in 4 of 4 trials. No agent edited a file. This shows that the abstention and its reason arrive in what the agent reads and that it reports them when asked; it does not show what an agent does with an abstention when nobody asks. Cost: $0.002.

Reproduce: `python3 bench/depth_eval/abstention_probe.py --model <provider/model> --sci <sci> --models <dir> --bench <report of run.py> --index <index directory of an agent_ab.py run> --out <dir>`.

## 5. Fifty small repositories, read finding by finding

To prepare messages to maintainers, sci was run at depth 1 on 50 public repositories of around 50 stars (3,141,286 lines of Python in all). For each one, at most three findings of each kind were taken from the top of the report, in code that ships, and read with their code; those that looked real were checked in the repository. The bar: would a maintainer agree in a minute that this is worth changing?

| Kind of finding | Read | Kept |
|---|---|---|
| Duplicated code (ranges aligned by the core) | 96 | 38 |
| Probable duplicates (learned model, depth 1) | 126 | 10 |
| Costly code (the core's rules) | 102 | 0 |

What this says:

- **Aligned duplicates are the output that holds up**: four in ten were worth a message. Those not kept are mostly twins made on purpose: a synchronous and an asynchronous version, one implementation per backend, thin wrappers of one API. Two findings were more than duplicates: a pair of mirrored functions where the copy kept a call of the original, and an access check present in eight copies and three variants.
- **A probable duplicate is a lead**, as section 3 says: 10 of 126 worth a message. A pair the core already aligned is not listed again, so these are the pairs the core could not align.
- **No cost alert was kept.** The rules match a shape and do not know the size of the data. What was read: a loop over a handful of items (the most frequent), a pagination or polling loop read as "one network call per item", a migration loop read as "one query per item", a call recognised by its name alone, a copy made once behind a guard, a list extended with `+=` read as a growing string. An agent editing the function knows the sizes and can judge the alert; a report sent to someone else cannot, and on small repositories the cost alerts are mostly noise.
- **Nobody outside has confirmed any of this.** The reading was done on the author's side, with an AI assistant; no message has been sent.

The verdict and the reason written for each finding quote the code of the repositories read, and are not published. Counts: `docs/research/data/v3.2/outreach_reading.json`.

## 6. The installation, rehearsed, then run for real

Before the release files were online, the installation was rehearsed. `release/v3.2/rehearse_install.py` packs the measured binary as the release archive of this machine, then follows the three steps of the [Install page](https://codequal.jpesquet.tech/en/install/) as they are printed, in an empty home directory and a fresh clone: `install.sh` in its offline mode (the same digest checks, the files copied instead of downloaded), `sci init --client claude`, `sci models status`. It then starts the MCP server the way the `.mcp.json` it wrote says, and asks it for an existing implementation of a function of the repository.

| | rich | peewee | sqlglot |
|---|---|---|---|
| Lines of Python | 51,670 | 68,174 | 170,409 |
| `install.sh`, files copied | 0.6 s | 1.1 s | 0.7 s |
| `sci init`: configuration, rules file and index | 2.8 s | 10.2 s | 15.5 s |
| First answer: server start, handshake, tool list, search | 0.2 s | 0.3 s | 0.5 s |
| **From the install script to the first answer** | **3.6 s** | **11.6 s** | **16.8 s** |

The download is not in these figures: 22 MB for the executable and the depth-1 models. On a connection of 2 Mbit/s or more, the whole thing stays under two minutes on the largest of the three.

The rehearsal then plays what an agent does in its first days, 9 calls per repository through the MCP server: a check of the untouched tree, a file added that repeats the function searched for and a check of it, a search, a commit, the same calls after the commit, `sci index` (0.3 s, 0.4 s and 0.7 s), then a new session. No call answered `UNKNOWN`. The slowest of the 27 took 0.5 s, the slowest right after the commit 0.4 s: a call whose exact snapshot is not indexed starts from the index published last and reads again only the files whose content changed.

Two things the rehearsal shows that are not successes. Until `.sci-gate.toml` is committed, every check answers `WARN` and says that the rules file differs from the base revision: that is the rule protecting a repository against an agent that would relax its own rules, and a new user meets it on the first check. And on peewee the function the rehearsal picks is a decorator, a function whose body is another function: the search finds it first, but the check after copying it names nothing at depth 1, where on rich and sqlglot it names the copied function as a probable duplicate.

Depth 2 was rehearsed on rich: after installing the encoder, `sci index --depth 2` encoded every function in 2 min 55 s, printing its progress each minute. A new server was then asked, at depth 2, for a draft the index had never seen (the function searched before, under another name): the answer came 4.3 s after the server was started, compared by meaning, with the function first; that wait is the encoder loading. The next search took 0.1 s.

Report: `docs/research/data/v3.2/install_rehearsal.json`.

**With the real download.** Once version 3.2.0 was published, the same script ran step 1 exactly as the Install page prints it (`--online`: the script fetched from the site, the executable and the models from the release), from the same server, again in an empty home directory and a fresh clone:

| | rich | peewee | sqlglot |
|---|---|---|---|
| `install.sh`, downloads included | 1.9 s | 2.0 s | 1.6 s |
| `sci init`: configuration, rules file and index | 2.7 s | 8.3 s | 18.1 s |
| First answer: server start, handshake, tool list, search | 0.2 s | 0.5 s | 0.5 s |
| **From the install command to the first answer** | **4.9 s** | **10.9 s** | **20.1 s** |

The server downloads at datacentre speed, so these figures say that the published files install and answer, not how long a home connection takes: for that, add the time to fetch 22 MB. The 27 calls of the first days were played again; none answered `UNKNOWN`, and the slowest took 0.8 s. At depth 2 on rich, fetching and installing the encoder took 20.9 s, `sci index --depth 2` 3 min 33 s, and the first search of a new server, for a draft the index had never seen, came after 5.2 s, compared by meaning, with the function first. Report: `docs/research/data/v3.2/install_online.json`.

**The released executable against the measured one.** Every figure of this page was measured on a build made on our server. The executables of the release are built by the workflow of the repository (`.github/workflows/release.yml`) from the same sources, on other machines; each indexes the repository once before it is attached, and the four of them (Linux and macOS, x86_64 and arm64) count the same functions in the same files as the measured build. The x86_64 Linux one, which the run above installed, was then given the blind search of section 2 again, with a depth-2 index it built from scratch: 12 of 50 at depth 0, 12 of 50 at depth 1 and 50 of 50 at depth 2 in the first ten. Search by search, 149 of 149 give the same rank, the same first result with the same score and the same number of results as the measured build; the comparison leaves out 1 depth-2 search that was answered without the encoder, which had not loaded in time (the case described in section 2; this answer still listed the original, sixth). It was also given the drafts of section 2 at the three depths, again on an index it built itself: 465 of 465 answers are the same field for field, times apart (ranks, probabilities, similarities, verdicts, cost estimates). Only the whole-repository searches differ, in how many pairs they scored before their time budget ran out. Reports: `docs/research/data/v3.2/blind_released.json`, `depth_bench_released.json`.

Not covered: a slow connection, a real agent (section 4 has real agents, with the server already configured), and the three other clients, whose configuration `sci init` writes and the tests check, but through which no server was started here. On macOS nothing was run beyond the workflow's own check (the executable starts and indexes the repository) and, for the Apple silicon one, the pull requests of section 7; the arm64 Linux executable was not measured either.

## 7. The GitHub Action, on pull requests

The action could not be run before the release existed: it downloads the executable from it. Once it did, the action was run on throwaway pull requests of the development repository, a private copy of this one (14,439 functions in 1,010 files, Rust and Python), on the GitHub-hosted runners `ubuntu-22.04` and `macos-15`, at depth 1. The change adds one file holding a copy of an existing function. 6 runs, each on both runners (`measurements.json`: `action_trial`).

- **Installation works on both.** The executable is downloaded and checked against `SHA256SUMS`, the depth-1 models are installed, the index is built.
- **As first published, the action answered `UNKNOWN` on this repository, and its summary hid why.** The repository holds 13 files sci cannot read (Rust files its frontend does not lower, and Python fixtures written to be invalid). A check answers for the whole repository, so one unreadable file in its scope makes it `UNKNOWN`. That rule is the engine's and is not new; what the trial showed is that the summary only said that the check had stopped early, and did not show the duplicate the check had found all the same. The summary now names the files, says how to get a verdict (list them under `exclude` in `.sci-gate.toml`, committed on the base branch) and lists what was found.
- **With those files excluded, macOS answered `WARN` and Linux `UNKNOWN`.** The hosted Linux runner needs up to 57.9 s to index this repository; at depths 0 and 1 `index_repository` stops after one minute whatever the caller asks (unless `.sci-gate.toml` raises `index_timeout_ms`), a call that runs out of time keeps nothing of its work (8 calls in a row, on our server with a short budget, each started again from nothing), and the check that follows then has to read the whole repository in its three seconds. That run spent 2 min 06 s to answer nothing. The action now runs `sci index` first, the terminal command, which has ten minutes; the two commits of the change then start from that index and read only what differs.
- **As it is now (`@v3`), both runners answer `WARN` and name the two functions**, on the base that excludes the unreadable files: 1 min 01 s for the whole step on Linux, 45.9 s of which for `sci index`, and 18.0 s on macOS (14.0 s). On the base that keeps them, both answer `UNKNOWN`, with the files named.

How often a repository holds a file sci cannot read: among the Python repositories scanned for section 5 and for the launch reports whose coverage was computed in full, 1 of 40 (2 of 124 of its files). This repository, in several languages and with fixtures written to be invalid, holds 13.

Depths 0 and 2 were not run on a runner. The step of the action was run at the three depths on our server (`action/check_local.py`, the released executable, the models installed from the release) on a clone of rich where a commit copies a function: `WARN` at each depth, with the probable duplicate named from depth 1 and, at depth 2, the existing functions nearest to the new code.

Not covered: the vector cache between runs, `fail-on`, a runner on a repository other than this one, and a repository so large that `sci index` needs more than its ten minutes.

## Time and memory

All times on a shared 4-core server, where other work competes for the processor.

**An agent's edit, with the MCP server already running** (68 drafts; each edit is followed by `update_index`, `find_existing_implementation` and `check_diff`):

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| The three calls, median | 473 ms | 609 ms | 1.44 s |
| The three calls, 9 times out of 10 under | 855 ms | 958 ms | 2.23 s |
| More than depth 0 per changed function, median | | 129 ms | 836 ms |
| Same, 9 times out of 10 under | | 200 ms | 1.62 s |
| First edit of the session | 914 ms | 966 ms | 6.63 s |
| Server memory, largest repository | 133 MB | 169 MB | 1.7 GB |

These times move with what else the shared server is doing, by about a tenth from one run to the next. The table is the campaign's run, and it came out slower than the same run on the previous build at every depth, depth 0 included, although nothing on that path had changed. So the harness was run 4 more times right after, alternating the two builds: the three calls at depth 0 took 462 ms on the previous build and 450 ms on this one, at depth 2 1.28 s and 1.32 s, and the median extra per changed function at depth 2 764 ms and 778 ms. The build is not slower; the table keeps the campaign's figures, which are slower than both later runs of the same build (`measurements.json`: `latency_ab`).

**From the command line, one process per call** (medians):

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| `check-diff` | 615 ms | 692 ms | 954 ms |
| `find-existing-implementation` | 348 ms | 383 ms | 497 ms |
| `compare-chunks` | 406 ms | 461 ms | 608 ms |
| `update-index` | 531 ms | 591 ms | 4.74 s |

At depth 2 a process that has new code to encode (here `update-index`) loads the encoder first; the MCP server loads it once, when it starts.

**First index at depth 2.** The index reads the first 128 tokens of each function. On our shared 4-core server, with nothing else running, a cold index repeated until complete (`bench/depth_eval/index_time.py`) took 8 min 07 s per 100,000 lines over the three repositories together: 6 min 20 s on rich, 6 min 52 s on sqlglot and 12 min 37 s on peewee, which holds about twice as many functions per line. On rented dedicated cores the encoder read the same functions at 2,366 tokens per second with 8 threads and 1,242 with 4: 2 min 52 s and 5 min 28 s per 100,000 lines for the three repositories together, 8 min 15 s for peewee alone with 4. Those two figures count the encoding alone; the rest of the index is the depth-0 index, 11.1 s per 100,000 lines on the shared server.

The length of that head view was chosen by measurement. The first builds read 256 tokens; the same drafts were run again with 160 and 128 (`SCI_HEAD_TOKENS`), on the same server:

| Head view | First index, per 100,000 lines (slowest run) | Helper in the first 10, first 5, first | Helper first, rewriting drafts only | Nearest functions name the helper | `recommendation` sentence names the helper | Drafts that already call the helper and get a lead anyway | Blind rewrite in the first 10, first 5, first |
|---|---|---|---|---|---|---|---|
| 128 tokens (default) | 8 min 44 s | 68 of 68, 68 of 68, 48 of 68 | 35 of 45 | 32 of 45 | 20 of 45 | 7 of 23 | 50 of 50, 49 of 50, 47 of 50 |
| 160 tokens | 9 min 47 s | 67 of 68, 66 of 68, 54 of 68 | 36 of 45 | 37 of 45 | 28 of 45 | 0 of 23 | 48 of 50, 47 of 50, 44 of 50 |
| 256 tokens | 13 min 27 s | 68 of 68, 67 of 68, 56 of 68 | 36 of 45 | 37 of 45 | 29 of 45 | 0 of 23 | 49 of 50, 48 of 50, 45 of 50 |

The drafts cover five helpers, of 99 to 189 tokens, so one helper moves many drafts at once: at 128 tokens the losses (helper first, helper named, leads on drafts that already call it) come almost all from one task, `rich_reuse_01`, whose 167-token helper drops from the first place to the third to fifth. The blind set has 50 distinct functions and moves the other way. We read this as no measurable difference in what is found, and a real but narrow loss in ranking at 128. The loss an agent is most likely to meet is in the one sentence it reads first. `recommendation` names the nearest existing function only from a cosine of 0.5, a threshold set with 256-token views, and the first 128 tokens of a helper sit a little further from a draft than the first 256 do. At 128 tokens the sentence names the helper for 20 of 45 rewriting drafts, against 29 of 45 at 256, names another function for 4 of 45 (against 3 of 45), and speaks to 7 of 23 drafts that already call their helper (against 0 of 23). Two of the three helpers longer than 128 tokens carry that loss: the 176-token helper of `peewee_reuse_01` is still the first nearest function of 8 of the 10 drafts that rewrite it, but below 0.5 for 6 of them, and the 167-token helper of `rich_reuse_01` is no longer first for any draft. The helper is still in the list of nearest functions the answer carries for 32 of 45. We kept the threshold: at 0.45 the nearest-function rule would name the helper for 30 of 45 drafts instead of 18 of 45, but another function for 10 of 45, and it would speak for 3 of 34 drafts that have nothing to find. This is not a corner case: 45 % of the functions of the three repositories are longer than 128 tokens, 37 % longer than 160 and 20 % longer than 256. For those the index ranks on the head alone; the probabilities are not affected, they read the whole function. On dedicated cores the 256-token view fits in the limit (7 min 26 s per 100,000 lines with 4 cores, 3 min 54 s with 8, encoding alone): `SCI_HEAD_TOKENS=256` is the better setting there, and the default is the one that holds on the slowest machine we have. The timings moved by about a tenth between two runs of the same setting (9 min 16 s and 9 min 47 s at 160 tokens), which is why 160, although under ten minutes both times, is not the default.

The shorter view moves work, it does not only remove it. A function longer than the head view needs its exact vector when it is judged, and with 256 tokens most functions were not longer. Per changed function, depth 2 now costs 836 ms more than depth 0 at the median and 1.62 s nine times out of ten; with 256 tokens it was 801 ms and 1.16 s. And the first whole-repository scan of sqlglot scores 1,824 pairs in its budget where it scored 3,984.

**Whole-repository duplicate search** on 170,409 lines, peak memory of the process: 2.6 GB at depth 0, 2.6 GB at depth 1, 4.2 GB at depth 2. At depth 1 the first call scored 1,144 of its 1,313 candidate pairs in 54.5 s and the second call all of them. At depth 2 the first call scored 1,824 of 7,230 in 9 min 14 s and marked its answer incomplete; a second call reached 2,448. A repository of that size is not covered in one sitting at depth 2: depth 1 is the level for a whole-repository pass, depth 2 for search and for the functions of a change.

## What went wrong on the way

- **The first depth-1 model failed its audit.** It never flagged a costly function: its cost model had been trained with code vectors and was served without them. A cost model trained without vectors replaced it and passed. Since then a candidate must beat the core on the tuning split before the audit split is opened, a check that was missing. The failed report is kept beside the passing one.
- **The first measurement campaign was killed for memory.** The cause was not the models: since v3.1 the first duplicate search after an index kept a private copy of every analysed module, 4.5 GB on 170,409 lines. Sharing the modules and bounding their cache brought it to 2.6 GB. The figures on this page come from the campaigns run after that fix.
- **More than half of the core's cost alerts on a real library were not costs.** Reading every alert on rich by hand: 27 alerts, 16 of them harmless (a test such as `index in (5, 6)`, a slice like `text[position:start]` that cuts a new piece on each pass, a `list(...)` around a value the loop has just made). The core now withholds these three patterns and reports 10 alerts on the same code; one real but minor alert went with them, in a demo script, because a name bound at module level is treated as changing. It still reports the copy of a container that does not change inside the loop, and the quadratic cases where a loop copies what it carries.
- **The first repository scans still listed alerts that were not costs.** Reading the reports written for other people's repositories showed five more patterns: a string started again at each pass of the loop and then extended, a `bytearray` extended in place, an array read with one index per axis (`grid[:, k]`), a dictionary or an f-string whose colon was taken for a slice, and a slice of a list that the loop had just made. The core no longer raises them. On 59 repositories (3,522,610 lines of Python) the alerts went from 1,908 to 1,574. The 199 removed alerts that the scans list were read one by one, 33 of them in their file: a first version of the rules had also removed 2 real repeated copies, the rules were narrowed and both are reported again. What remains is still a list of leads: the database and network alerts go by the name of the call, and a static rule does not know how large the data is.
- **With a real agent, the first search of a depth-2 session came back empty.** The search loaded the encoder inside its own time budget; on a cold or busy machine it ran out of time and answered `UNKNOWN`. The server now loads the encoder in the background when it starts, and a call that cannot wait answers without it and says so. The same trials showed an agent passing `depth: 1` to a server configured for depth 2, because the parameter's description said "defaults to 1"; the description now says to leave it out. And the first count of "the agent read a probability" was zero everywhere because the harness did not record the answers; it does now, and the trials above were run again.
- **At depth 2 a repository scan first scored 240 pairs in its budget**, because each pair waited for its exact vectors. Scoring first the pairs whose vectors are cached brought it to 3,840. That was with 256-token head views; with the 128 of the release fewer exact vectors are in the cache after the index, and the first call scores 1,824.
- **The first depth-2 index was too slow for the rule we had set.** Reading 256 tokens of each function took 13 min 27 s per 100,000 lines on the shared 4-core server over the three repositories, against a limit of ten minutes. Our first account of it gave rich and sqlglot and left out peewee, the densest of the three and the slowest. Another runtime for the same model, ONNX Runtime, read the same functions 20 % faster: not enough, and not worth a native dependency. Reading 128 tokens brought the index to 8 min 07 s with the same helpers found ([time and memory](#time-and-memory)).
- **The first rehearsal of the installation failed on two repositories of three.** It was run late, on the build every figure had been measured on until then, and following the Install page: the first search of the agent answered in 2.6 s on rich and ran out of its 3 s on peewee and sqlglot (`docs/research/data/v3.2/install_rehearsal_first.json`). Five defects were behind it, none of which a benchmark had met, because each harness indexed the exact revision it measured, under the default rules. The index command printed on the page lacked a parameter and failed. `sci init` wrote a rules file, and a call under rules that are not committed did not reuse the index of `HEAD`, so it read the whole repository again within 3 s. Every commit left the index behind in the same way, until someone indexed again. A call that ran out of time said so and nothing else. And the rules file selected `*.sql` and `*.prisma` files, which no frontend reads: on a repository holding one such file, every check answered `UNKNOWN` for incomplete coverage. Now `sci init` builds the index itself and selects only what is read; a call starts from the index published last and reads again only what changed; a call that still runs out of time says which command to run; the server sends the agent a short description of when to call which tool; and `sci index` refreshes the index from a terminal. Sections 2, 4 and 6, the times and the memory figures were measured again on the build that has these changes.
- **The GitHub Action had never run on a runner before the release, and its first runs answered nothing useful.** It needs the release to exist, so it had only been tried locally, step by step. On real pull requests it first answered `UNKNOWN` with a summary that hid both the cause and the finding, then timed out on Linux where macOS answered. Both are corrected in the action, without a change to the engine (section 7).
- **The first count of what the search showed the agents was too generous by one function.** It matched names loosely, so `_split_text`, the private function behind rich's `split_text`, was counted as the helper itself: 19 trials of 20 on the previous build, where an exact match gives 18. The counts in section 4 match names exactly and give the private function apart.
- **The first lists of probable duplicates were dominated by one-line twins and test functions.** The order was changed (production first, shared vocabulary, larger functions first) and the hand review above was redone on the final order.

## Limits

- The learned models judge Python only.
- The pair model recognises copies that were edited; two independent writings of one need often escape it at depth 1.
- The probability is calibrated on benchmark clones and is optimistic on real code.
- The learned cost model adds little on real changes, and the core's cost rules are noisy on small repositories: of 102 alerts read on 50 repositories, none was worth reporting to a maintainer.
- The `recommendation` sentence of `check_diff` is advisory and the verdict does not depend on it. In the one live trial where it named the right helper under a passing verdict, the agent kept its duplicate. `check_diff` also compares a new function with its three nearest only, so the sentence can reach a function that already calls the right helper when that helper is the fourth.
- Depth 2 needs a first index that takes minutes on a large repository (8 min 07 s per 100,000 lines on a small shared server, 12 min 37 s for code as dense as peewee's), and about 1.7 GB of memory for the server.
- A check answers `UNKNOWN` for the whole repository as soon as one file in its scope cannot be read, until that file is excluded in `.sci-gate.toml` (section 7). And at depths 0 and 1 a tool call that indexes a repository stops after one minute by default and keeps nothing: on a machine too slow for that, index with `sci index` first, as the action does.
- Three repositories, a few dozen drafts, one labeller: the direction of each effect is clear, its size is not known to the point.

## Reproduce

```sh
cargo build --locked --release -p sci-cli --features ml
./target/release/sci models install --depth 2

# Real repositories, one process per call (section 2 and the command-line times)
python3 bench/depth_eval/run.py --sci target/release/sci --models ~/.local/share/sci/models \
    --repos-dir ~/.cache/sci_oss_repos --out depth_bench.json
# Blind rewrites
python3 bench/depth_eval/blind.py measure --sci target/release/sci --models ~/.local/share/sci/models \
    --repos-dir ~/.cache/sci_oss_repos --out blind.json
# An agent's edit against a running server
python3 bench/depth_eval/latency.py --sci target/release/sci --models ~/.local/share/sci/models \
    --repos-dir ~/.cache/sci_oss_repos --out latency.json
# Probable duplicates to read, then their score from bench/depth_eval/review_labels.json
python3 bench/depth_eval/review.py collect --sci target/release/sci --models ~/.local/share/sci/models \
    --repos-dir ~/.cache/sci_oss_repos --depths 1 --out review.json
python3 bench/depth_eval/review.py score --pairs review.json --out review_depth1.json
# Costly-code alerts of two builds on the same clones, and the alerts only the first one raises
python3 bench/depth_eval/cost_alerts.py scan --sci <earlier build> --out before <clone> <clone> ...
python3 bench/depth_eval/cost_alerts.py scan --sci target/release/sci --out after <clone> <clone> ...
python3 bench/depth_eval/cost_alerts.py compare --before before --after after --out cost_alerts_scans.json
```

The repositories are pinned by `bench/agent_ab_oss/repos.lock`. The audit reports are written by the training jobs under `ml/`; running them again needs the training data, which is not in this repository.
