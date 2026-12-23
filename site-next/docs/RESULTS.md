# Results of v{n:version}: what the learned models add to the deterministic core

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
| Duplicates, strict F1 | {n:audit.base.strict_f1} | {n:audit.d1.strict_f1} | {n:audit.d2.strict_f1} | {n:audit.pairs} pairs |
| Rewritten duplicates (types 3 and 4), F1 | {n:audit.base.type34_f1} | {n:audit.d1.type34_f1} | {n:audit.d2.type34_f1} | |
| Duplicated lines inside a function, F1 | {n:audit.base.span_f1} | {n:audit.d1.span_f1} | {n:audit.d2.span_f1} | |
| Existing function found in the first 10 | {n:audit.base.recall10} | {n:audit.d1.recall10} | {n:audit.d2.recall10} | {n:audit.recall_queries} queries |
| Costly functions flagged, F1 | {n:audit.base.action_f1} | {n:audit.d1.action_f1} | {n:audit.d2.action_f1} | {n:audit.cost_functions} functions |
| Costly line named first | {n:audit.base.top1} | {n:audit.d1.top1} | {n:audit.d2.top1} | {n:audit.hotspot_functions} functions |

Precision and recall behind the F1 figures:

| | Depth 1 | Depth 2 |
|---|---|---|
| Duplicates: precision / recall | {n:audit.d1.strict_precision} / {n:audit.d1.strict_recall} | {n:audit.d2.strict_precision} / {n:audit.d2.strict_recall} |
| Costly functions: precision / recall | {n:audit.d1.action_precision} / {n:audit.d1.action_recall} | {n:audit.d2.action_precision} / {n:audit.d2.action_recall} |
| False cost alerts on already optimal functions | {n:audit.d1.false_alerts} | {n:audit.d2.false_alerts} |

"No model" is the deterministic core used as a classifier: a pair is a duplicate when the core aligns it above its own threshold, a function is costly when its bound says so.

Read this table with four caveats:

- **The data is easier than real code.** The pairs come from clone benchmarks. The costly functions are built from known patterns, with labels that follow from the construction.
- **"Found in the first 10" rests on {n:audit.recall_queries} queries.** Both depths reach {n:audit.d2.recall10}; the figure cannot tell them apart.
- **The split was opened three times.** Once for the first campaign, then twice for the second: the first depth-1 candidate failed (it flagged no costly function at all, F1 0.00) and was replaced by a second one, audited in turn. Each opening wears the split a little. The reports of both candidates are in the data directory.
- **Two checks fixed earlier were not met** and are recorded as such in the reports: the stricter thresholds set before the first campaign (`preregistered_gates_passed: false`), and the absence of drift between training and audit data (`drift_free: false`). The rule above replaced those thresholds, by a decision of the project's owner, before the second campaign.

A last split, the test split, was never opened. It stays available for an independent check.

## 2. Real repositories, agent drafts

Three Python repositories pinned by commit: sqlglot, rich and peewee, {n:bench.lines} lines of Python. The drafts are the distinct changes that agents wrote in an earlier benchmark of this project, for tasks where a function of the repository already does the job, plus the reference and naive solutions of each task: {n:bench.drafts} drafts, of which {n:bench.duplicating} rewrite the existing function and {n:bench.clean} call it as they should.

Each draft is written into a fresh clone, then sci is asked three questions.

**"Are these two functions duplicates?"** (`compare_chunks`, the draft against the function it rewrites)

| On the {n:bench.duplicating} rewrites | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Answers "duplicate" | {n:bench.d0.duplicating.duplicate} | {n:bench.d1.duplicating.duplicate} | {n:bench.d2.duplicating.duplicate} |
| Answers "not a duplicate" (wrongly) | {n:bench.d0.duplicating.not_duplicate} | {n:bench.d1.duplicating.not_duplicate} | {n:bench.d2.duplicating.not_duplicate} |
| Gives no answer | {n:bench.d0.duplicating.no_answer} | {n:bench.d1.duplicating.no_answer} | {n:bench.d2.duplicating.no_answer} |
| … of which: depth 2 abstains, the depth-1 model answers "duplicate" beside it | | | {n:bench.d2.duplicating.depth1} |

| On the {n:bench.clean} correct drafts | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Answers "duplicate" (wrongly) | {n:bench.d0.clean.duplicate} | {n:bench.d1.clean.duplicate} | {n:bench.d2.clean.duplicate} |
| Answers "not a duplicate" | {n:bench.d0.clean.not_duplicate} | {n:bench.d1.clean.not_duplicate} | {n:bench.d2.clean.not_duplicate} |
| Gives no answer | {n:bench.d0.clean.no_answer} | {n:bench.d1.clean.no_answer} | {n:bench.d2.clean.no_answer} |
| … of which: depth 2 abstains, the depth-1 model answers "duplicate" beside it (wrongly) | | | {n:bench.d2.clean.depth1} |

A correct draft calls the existing function; compared with it, it is a thin wrapper, and a "duplicate" answer there is a false alarm.

The two models do not fail on the same pairs. The depth-2 model abstains on rewrites that the depth-1 model recognises, and the reverse. At depth 2, sci therefore gives the depth-1 answer beside an abstention (`data.ml.depth1`) and says so in its sentence, without merging the two into one verdict: merged, depth 2 would recognise more rewrites and raise more false alarms, in the proportions the two "of which" lines show.

**"Is there already a function for this?"** (`find_existing_implementation`, rank of the expected function)

| Over the {n:bench.drafts} drafts | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| First | {n:bench.d0.top1} | {n:bench.d1.top1} | {n:bench.d2.top1} |
| In the first 5 | {n:bench.d0.top5} | {n:bench.d1.top5} | {n:bench.d2.top5} |
| In the first 10 | {n:bench.d0.top10} | {n:bench.d1.top10} | {n:bench.d2.top10} |

Depth 1 does not change search: it judges pairs, it does not look for them. The encoder of depth 2 is what finds a function by its meaning.

The drafts above were written by agents that could read the repository, so they often borrow its names. A harder version: {n:blind.drafts} helpers written again by a model that was given only a description of the need and never saw the original.

| Blind rewrites | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| First | {n:blind.d0.top1} | {n:blind.d1.top1} | {n:blind.d2.top1} |
| In the first 5 | {n:blind.d0.top5} | {n:blind.d1.top5} | {n:blind.d2.top5} |
| In the first 10 | {n:blind.d0.top10} | {n:blind.d1.top10} | {n:blind.d2.top10} |

Each of these calls is a new process that loads the encoder before it answers. On the shared server, short of memory, that loading sometimes takes more than the 8 seconds a call waits: the answer then lists nothing, says the encoder was still loading, and is counted as a miss. In this run it happened to {n:blind.d2.empty} of the blind searches, one after the other on rich, and to none of the searches from a draft. The blind searches were run again later the same day with nothing changed: none came back empty, and the helper was first for {n:blind.again.d2.top1}, in the first 5 for {n:blind.again.d2.top5} and in the first 10 for {n:blind.again.d2.top10} (`blind_again.json`). The table keeps the first run. A server that stays up loads the encoder once (section 4 and the times below are measured that way).

**"Is this change acceptable?"** (`check_diff`)

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Rewrites: the existing function is named as a probable duplicate | {n:bench.d0.named} | {n:bench.d1.named} | {n:bench.d2.named} |
| Rewrites: the existing function is shown among the nearest | {n:bench.d0.review_names_helper} | {n:bench.d1.review_names_helper} | {n:bench.d2.review_names_helper} |
| Correct drafts: a lead is offered all the same | {n:bench.d0.clean_review} | {n:bench.d1.clean_review} | {n:bench.d2.clean_review} |
| Control drafts (nothing to find): a lead is offered | {n:bench.d0.control_review} | {n:bench.d1.control_review} | {n:bench.d2.control_review} |
| Verdicts, PASS / WARN / FAIL / UNKNOWN | {n:bench.d0.verdicts} | {n:bench.d1.verdicts} | {n:bench.d2.verdicts} |

The verdict line is the same at every depth by construction: the models add advice, they do not vote.

**Cost.** The same benchmark holds drafts that add a costly loop or a query in a loop.

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| Costly drafts flagged by the core's verdict | {n:bench.d0.costly_flagged} | {n:bench.d1.costly_flagged} | {n:bench.d2.costly_flagged} |
| Costly drafts with an alert from the cost model | {n:bench.d0.costly_ml} | {n:bench.d1.costly_ml} | {n:bench.d2.costly_ml} |
| Functions for which the cost model gives an answer | {n:bench.d0.cost_answers} | {n:bench.d1.cost_answers} | {n:bench.d2.cost_answers} |

On the audit split the cost model is strong. On these real changes it adds almost nothing to the core. It is shipped because it is not wrong when it speaks (no false alert on the audit's optimal functions), and because naming the costly line of a function whose bound is opaque helps a reader. The gain measured on real code comes from duplicates.

## 3. Probable duplicates, read by hand

`find_duplicates` was run over the three whole repositories at depth 1 and depth 2. The answer lists at most 100 pairs per repository, production code first. For each depth and each repository, pairs were drawn at random from that list and read one by one. Three labels: **duplicate** (same job, one should go), **near** (same shape or same family, worth opening, not always worth merging), **unrelated**.

| Production code | Depth 1 | Depth 2 |
|---|---|---|
| Pairs read | {n:review.d1.production.n} | {n:review.d2.production.n} |
| Duplicate | {n:review.d1.production.dup} | {n:review.d2.production.dup} |
| Near | {n:review.d1.production.near} | {n:review.d2.production.near} |
| Unrelated | {n:review.d1.production.no} | {n:review.d2.production.no} |
| Worth opening (duplicate or near) | {n:review.d1.production.useful_pct} | {n:review.d2.production.useful_pct} |

What this says:

- **The announced probability is too optimistic on real code.** Nearly all of these pairs were announced above 0.99. The model was calibrated on benchmark clones, where a high score means "the same function"; in a real repository it more often means "the same shape".
- **As a list of things to open, it is useful**; as a list of things to delete, it is not.
- **The order matters more than the score.** The list starts with the pairs whose two functions name the same things (`symbol_agreement` of 0.8 or more), largest first. Read apart, the two groups do not have the same worth:

| Production code, worth opening | Depth 1 | Depth 2 |
|---|---|---|
| Pairs that name the same things | {n:review.d1.shared.useful} | {n:review.d2.shared.useful} |
| The other pairs | {n:review.d1.other.useful} | {n:review.d2.other.useful} |

  True duplicates: {n:review.d1.shared.dup} and {n:review.d2.shared.dup} in the first group, {n:review.d1.other.dup} and {n:review.d2.other.dup} in the second. The draw is random over the first 100 pairs of each list, so it reads the tail as much as the head: an agent that opens the first pairs sees the first group. The answer's reading note says so.
- **The labels come from the author's side** (pairs read one by one with an AI assistant), not from a third party, and the samples are small.

Tests are listed apart: test functions resemble each other by construction, and reporting them with production code buried the useful pairs.

## 4. Live agents

An agent ({n:agents.model}, driven by opencode) gets a task in a clone of sqlglot, rich or peewee, with sci's MCP tools and the instruction to use them. Twelve tasks: five where the repository already has the function to write, four where the obvious solution is costly (a query or a scan inside a loop), three controls with nothing to find. Each task runs twice per arm. Only what sci answers changes between arms: the deterministic v3.1 binary, then v3.2 at depth 1 and at depth 2. That makes {n:agents.trials} trials, and the whole set was run twice on the measured build, one run after the other: {n:agents.both.trials} trials. The same set had been run four times before: twice on the build that preceded it, which gave the same answers on an indexed repository but did not yet send the agent instructions when it connected, and twice on the two builds before that, whose index read 256 tokens of each function. Those are the last rows of the table.

| | v3.1 | Depth 1 | Depth 2 |
|---|---|---|---|
| Task tests passed | {n:agents.both.v31.passed} | {n:agents.both.depth1.passed} | {n:agents.both.depth2.passed} |
| Existing function reused, first run | {n:agents.run1.v31.reused} | {n:agents.run1.depth1.reused} | {n:agents.run1.depth2.reused} |
| Existing function reused, second run | {n:agents.v31.reused} | {n:agents.depth1.reused} | {n:agents.depth2.reused} |
| **Existing function reused, both runs** | {n:agents.both.v31.reused} | {n:agents.both.depth1.reused} | {n:agents.both.depth2.reused} |
| Existing function reused, the two runs on the previous build | {n:agents.previous.v31.reused} | {n:agents.previous.depth1.reused} | {n:agents.previous.depth2.reused} |
| Existing function reused, the two earlier runs (256-token index) | {n:agents.earlier.v31.reused} | {n:agents.earlier.depth1.reused} | {n:agents.earlier.depth2.reused} |
| Existing function reused, the six runs | {n:agents.all.v31.reused} | {n:agents.all.depth1.reused} | {n:agents.all.depth2.reused} |
| Duplicates left in the repository, both runs | {n:agents.both.v31.duplicates} | {n:agents.both.depth1.duplicates} | {n:agents.both.depth2.duplicates} |
| Costly constructs added | {n:agents.both.v31.regressions} | {n:agents.both.depth1.regressions} | {n:agents.both.depth2.regressions} |
| Trials where the agent read a probability | {n:agents.both.v31.saw_probability} | {n:agents.both.depth1.saw_probability} | {n:agents.both.depth2.saw_probability} |
| Trials where the agent read a recommendation sentence | {n:agents.both.v31.saw_recommendation} | {n:agents.both.depth1.saw_recommendation} | {n:agents.both.depth2.saw_recommendation} |
| Trials where the agent set `depth` itself | {n:agents.both.v31.set_depth_itself} | {n:agents.both.depth1.set_depth_itself} | {n:agents.both.depth2.set_depth_itself} |
| Calls that ran out of time | {n:agents.both.v31.timed_out_calls} | {n:agents.both.depth1.timed_out_calls} | {n:agents.both.depth2.timed_out_calls} |
| Time spent inside sci per trial, median (second run) | {n:agents.v31.mcp_ms} | {n:agents.depth1.mcp_ms} | {n:agents.depth2.mcp_ms} |
| Length of a trial, median (second run) | {n:agents.v31.agent_s} | {n:agents.depth1.agent_s} | {n:agents.depth2.agent_s} |

How to read it:

- **Every patch passes its tests in every arm.** The difference is in what the patch leaves behind.
- **Depth 2 is what changes the outcome: {n:agents.both.depth2.reused} against {n:agents.both.v31.reused}.** Its search by meaning lists the existing helper in {n:agents.read.search_listed} reuse trials, first or second in {n:agents.read.search_top2}, and in {n:agents.read.search_lists_its_implementation_only} more it lists the private function that helper wraps, a few lines above it in the same file; the core's search lists the helper for two of the five tasks. In every trial but one the agent calls the helper from its first version. In that one the search had listed the helper first, the agent wrote its own function all the same, `check_diff` passed, and the agent kept it: the one duplicate depth 2 left.
- **The `recommendation` sentence changed no outcome.** It reached the agent in {n:agents.read.trials_with_sentence} trials of the depth-2 arm. Once it named the helper, in the trial just described: the verdict was a pass, the sentence says of itself that it is advisory, and the agent left its duplicate. Once it reached an agent whose function already called the helper: `check_diff` compares a new function with its three nearest, the helper was not among them (the private function it wraps was), so the sentence said the function called none of them and named another. Four times it came on one cost task, where it pointed to a related method. A probable duplicate named under a passing verdict is easy to pass over; whether that case should be a warning is left open (see [Limits](#limits)).
- **Neither the shorter head view nor the instructions the server now sends changed the outcome that can be seen here.** With a 256-token index, depth 2 reused the helper in {n:agents.earlier.depth2.reused} trials; with the 128-token index, in {n:agents.previous.depth2.reused} on the previous build and {n:agents.both.depth2.reused} on the measured one. Over the six runs: {n:agents.all.depth2.reused} at depth 2, {n:agents.all.depth1.reused} at depth 1, {n:agents.all.v31.reused} with the core alone.
- **Depth 1 shows no effect of its own here: {n:agents.both.depth1.reused}, against {n:agents.both.v31.reused} for the core alone.** The agent never read a probability at depth 1 ({n:agents.both.depth1.saw_probability}): when it reused the helper there was no pair to score, and when it did not, the rewrite shared neither names nor shape with the helper, so the pair was never proposed to the model. Run by run, with the same answers from sci, depth 1 scored {n:agents.all.depth1.by_run} of 10 and the core alone {n:agents.all.v31.by_run}: that spread is the agent's own variation, and it is the size of what ten trials cannot see. What depth 1 adds is measured in section 2, on pairs it is asked about.
- **No task separates the arms cleanly.** The reuse tasks solved in every trial of every arm number {n:agents.both.reuse.every_arm} of {n:agents.reuse.tasks}; on the others the agent sometimes finds the helper by reading the repository and sometimes does not.
- **No abstention was shown to an agent** in these trials: no agent called `compare_chunks`, the tool that abstains. A separate, directed probe checks that path (below). No agent added a costly construct in any arm either, so the trials say nothing about cost.
- **The cost in time is small next to the agent's own.** A trial lasts {n:agents.v31.agent_s}, {n:agents.depth1.agent_s} and {n:agents.depth2.agent_s} at the median; sci accounts for {n:agents.v31.mcp_ms}, {n:agents.depth1.mcp_ms} and {n:agents.depth2.mcp_ms} of it. The {n:agents.both.trials} trials cost {n:agents.both.cost_usd} of model calls.

Limits: one agent model, twelve tasks written by the author, four trials per task and arm. Each patch is judged on a clean checkout by oracles the agent never sees: the task's tests, whether the patch calls the existing helper or carries a second implementation of it, whether it adds the costly construct. The trials tell whether the learned answer reaches the agent and whether the agent acts on it. They do not measure how often this happens in someone else's repository. One trial of the first run was run a second time, alone, after the campaign: at depth 1 the agent program had exited before its first model call, with no patch and no call to sci, and counting it would have charged that arm with a failure that was not its own. Both attempts are in `measurements.json` (`agent_trial_run_again`). In three trials the agent passed `depth` itself: twice the level its server already had, and once depth 2 from the depth-1 arm, for one call that the server served at depth 2 because the encoder is installed on the machine; that trial did not reuse the helper.

Reproduce: `python3 bench/depth_eval/agent_ab.py --model <provider/model> --v31 <v3.1 binary> --sci <sci> --models <dir> --out <dir>` (needs `opencode` and a model key).

### Does an abstention reach the agent?

A directed probe, because the free trials never met one. The agent is given a pending change on which the benchmark knows the model abstains, and is told to call `compare_chunks` on the new function and the existing one, then to report three lines: verdict, probability, reason. {n:abstain.trials} trials, six per depth, on drafts of the three repositories.

| | Depth 1 | Depth 2 | Both |
|---|---|---|---|
| The tool abstained, as received by the agent over MCP | {n:abstain.d1.abstained} | {n:abstain.d2.abstained} | {n:abstain.tool_abstained} |
| The agent answered "undetermined" | {n:abstain.d1.said} | {n:abstain.d2.said} | {n:abstain.agent_said_undetermined} |
| The agent repeated the tool's reason | {n:abstain.d1.read} | {n:abstain.d2.read} | {n:abstain.agent_repeated_reason} |

The {n:abstain.reasons} reasons the models give were both met: "the resolution views disagree on the direction of the verdict", and "duplicate probability 0.895 is between the guaranteed bounds 0.024 and 0.976". In the second case the agent also reported the probability, in {n:abstain.bounds.reported} trials. No agent edited a file. This shows that the abstention and its reason arrive in what the agent reads and that it reports them when asked; it does not show what an agent does with an abstention when nobody asks. Cost: {n:abstain.cost_usd}.

Reproduce: `python3 bench/depth_eval/abstention_probe.py --model <provider/model> --sci <sci> --models <dir> --bench <report of run.py> --index <index directory of an agent_ab.py run> --out <dir>`.

## 5. Fifty small repositories, read finding by finding

To prepare messages to maintainers, sci was run at depth 1 on {n:field.repositories} public repositories of around 50 stars ({n:field.lines} lines of Python in all). For each one, at most three findings of each kind were taken from the top of the report, in code that ships, and read with their code; those that looked real were checked in the repository. The bar: would a maintainer agree in a minute that this is worth changing?

| Kind of finding | Read | Kept |
|---|---|---|
| Duplicated code (ranges aligned by the core) | {n:field.duplicated.read} | {n:field.duplicated.kept} |
| Probable duplicates (learned model, depth 1) | {n:field.probable.read} | {n:field.probable.kept} |
| Costly code (the core's rules) | {n:field.costly.read} | {n:field.costly.kept} |

What this says:

- **Aligned duplicates are the output that holds up**: four in ten were worth a message. Those not kept are mostly twins made on purpose: a synchronous and an asynchronous version, one implementation per backend, thin wrappers of one API. Two findings were more than duplicates: a pair of mirrored functions where the copy kept a call of the original, and an access check present in eight copies and three variants.
- **A probable duplicate is a lead**, as section 3 says: {n:field.probable.of} worth a message. A pair the core already aligned is not listed again, so these are the pairs the core could not align.
- **No cost alert was kept.** The rules match a shape and do not know the size of the data. What was read: a loop over a handful of items (the most frequent), a pagination or polling loop read as "one network call per item", a migration loop read as "one query per item", a call recognised by its name alone, a copy made once behind a guard, a list extended with `+=` read as a growing string. An agent editing the function knows the sizes and can judge the alert; a report sent to someone else cannot, and on small repositories the cost alerts are mostly noise.
- **Nobody outside has confirmed any of this.** The reading was done on the author's side, with an AI assistant; no message has been sent.

The verdict and the reason written for each finding quote the code of the repositories read, and are not published. Counts: `docs/research/data/v3.2/outreach_reading.json`.

## 6. The installation, rehearsed, then run for real

Before the release files were online, the installation was rehearsed. `release/v3.2/rehearse_install.py` packs the measured binary as the release archive of this machine, then follows the three steps of the [Install page](https://codequal.jpesquet.tech/en/install/) as they are printed, in an empty home directory and a fresh clone: `install.sh` in its offline mode (the same digest checks, the files copied instead of downloaded), `sci init --client claude`, `sci models status`. It then starts the MCP server the way the `.mcp.json` it wrote says, and asks it for an existing implementation of a function of the repository.

| | rich | peewee | sqlglot |
|---|---|---|---|
| Lines of Python | {n:install.rich.lines} | {n:install.peewee.lines} | {n:install.sqlglot.lines} |
| `install.sh`, files copied | {n:install.rich.install} | {n:install.peewee.install} | {n:install.sqlglot.install} |
| `sci init`: configuration, rules file and index | {n:install.rich.connect} | {n:install.peewee.connect} | {n:install.sqlglot.connect} |
| First answer: server start, handshake, tool list, search | {n:install.rich.first} | {n:install.peewee.first} | {n:install.sqlglot.first} |
| **From the install script to the first answer** | **{n:install.rich.total}** | **{n:install.peewee.total}** | **{n:install.sqlglot.total}** |

The download is not in these figures: {n:install.download} for the executable and the depth-1 models. On a connection of {n:install.min_mbit} Mbit/s or more, the whole thing stays under two minutes on the largest of the three.

The rehearsal then plays what an agent does in its first days, {n:install.calls_per_repository} calls per repository through the MCP server: a check of the untouched tree, a file added that repeats the function searched for and a check of it, a search, a commit, the same calls after the commit, `sci index` ({n:install.rich.refresh}, {n:install.peewee.refresh} and {n:install.sqlglot.refresh}), then a new session. No call answered `UNKNOWN`. The slowest of the {n:install.calls} took {n:install.slowest_call}, the slowest right after the commit {n:install.slowest_after_commit}: a call whose exact snapshot is not indexed starts from the index published last and reads again only the files whose content changed.

Two things the rehearsal shows that are not successes. Until `.sci-gate.toml` is committed, every check answers `WARN` and says that the rules file differs from the base revision: that is the rule protecting a repository against an agent that would relax its own rules, and a new user meets it on the first check. And on peewee the function the rehearsal picks is a decorator, a function whose body is another function: the search finds it first, but the check after copying it names nothing at depth 1, where on rich and sqlglot it names the copied function as a probable duplicate.

Depth 2 was rehearsed on {n:install.d2.repo}: after installing the encoder, `sci index --depth 2` encoded every function in {n:install.d2.index}, printing its progress each minute. A new server was then asked, at depth 2, for a draft the index had never seen (the function searched before, under another name): the answer came {n:install.d2.first} after the server was started, compared by meaning, with the function first; that wait is the encoder loading. The next search took {n:install.d2.second}.

Report: `docs/research/data/v3.2/install_rehearsal.json`.

**With the real download.** Once version {n:version} was published, the same script ran step 1 exactly as the Install page prints it (`--online`: the script fetched from the site, the executable and the models from the release), from the same server, again in an empty home directory and a fresh clone:

| | rich | peewee | sqlglot |
|---|---|---|---|
| `install.sh`, downloads included | {n:install.online.rich.install} | {n:install.online.peewee.install} | {n:install.online.sqlglot.install} |
| `sci init`: configuration, rules file and index | {n:install.online.rich.connect} | {n:install.online.peewee.connect} | {n:install.online.sqlglot.connect} |
| First answer: server start, handshake, tool list, search | {n:install.online.rich.first} | {n:install.online.peewee.first} | {n:install.online.sqlglot.first} |
| **From the install command to the first answer** | **{n:install.online.rich.total}** | **{n:install.online.peewee.total}** | **{n:install.online.sqlglot.total}** |

The server downloads at datacentre speed, so these figures say that the published files install and answer, not how long a home connection takes: for that, add the time to fetch {n:install.download}. The {n:install.online.calls} calls of the first days were played again; none answered `UNKNOWN`, and the slowest took {n:install.online.slowest_call}. At depth 2 on {n:install.d2.repo}, fetching and installing the encoder took {n:install.online.d2.install}, `sci index --depth 2` {n:install.online.d2.index}, and the first search of a new server, for a draft the index had never seen, came after {n:install.online.d2.first}, compared by meaning, with the function first. Report: `docs/research/data/v3.2/install_online.json`.

**The released executable against the measured one.** Every figure of this page was measured on a build made on our server. The executables of the release are built by the workflow of the repository (`.github/workflows/release.yml`) from the same sources, on other machines; each indexes the repository once before it is attached, and the four of them (Linux and macOS, x86_64 and arm64) count the same functions in the same files as the measured build. The x86_64 Linux one, which the run above installed, was then given the blind search of section 2 again, with a depth-2 index it built from scratch: {n:released.blind.d0.top10} at depth 0, {n:released.blind.d1.top10} at depth 1 and {n:released.blind.d2.top10} at depth 2 in the first ten. Search by search, {n:released.blind.same} give the same rank, the same first result with the same score and the same number of results as the measured build; the comparison leaves out {n:released.blind.d2.not_by_meaning} depth-2 search that was answered without the encoder, which had not loaded in time (the case described in section 2; this answer still listed the original, sixth). It was also given the drafts of section 2 at the three depths, again on an index it built itself: {n:released.bench.same} answers are the same field for field, times apart (ranks, probabilities, similarities, verdicts, cost estimates). Only the whole-repository searches differ, in how many pairs they scored before their time budget ran out. Reports: `docs/research/data/v3.2/blind_released.json`, `depth_bench_released.json`.

Not covered: a slow connection, a real agent (section 4 has real agents, with the server already configured), and the three other clients, whose configuration `sci init` writes and the tests check, but through which no server was started here. On macOS nothing was run beyond the workflow's own check (the executable starts and indexes the repository) and, for the Apple silicon one, the pull requests of section 7; the arm64 Linux executable was not measured either.

## 7. The GitHub Action, on pull requests

The action could not be run before the release existed: it downloads the executable from it. Once it did, the action was run on throwaway pull requests of the development repository, a private copy of this one ({n:action.functions} functions in {n:action.files} files, Rust and Python), on the GitHub-hosted runners `ubuntu-22.04` and `macos-15`, at depth 1. The change adds one file holding a copy of an existing function. {n:action.runs} runs, each on both runners (`measurements.json`: `action_trial`).

- **Installation works on both.** The executable is downloaded and checked against `SHA256SUMS`, the depth-1 models are installed, the index is built.
- **As first published, the action answered `UNKNOWN` on this repository, and its summary hid why.** The repository holds {n:action.unreadable} files sci cannot read (Rust files its frontend does not lower, and Python fixtures written to be invalid). A check answers for the whole repository, so one unreadable file in its scope makes it `UNKNOWN`. That rule is the engine's and is not new; what the trial showed is that the summary only said that the check had stopped early, and did not show the duplicate the check had found all the same. The summary now names the files, says how to get a verdict (list them under `exclude` in `.sci-gate.toml`, committed on the base branch) and lists what was found.
- **With those files excluded, macOS answered `WARN` and Linux `UNKNOWN`.** The hosted Linux runner needs up to {n:action.linux.index_slowest} to index this repository; at depths 0 and 1 `index_repository` stops after one minute whatever the caller asks (unless `.sci-gate.toml` raises `index_timeout_ms`), a call that runs out of time keeps nothing of its work ({n:action.retry.calls} calls in a row, on our server with a short budget, each started again from nothing), and the check that follows then has to read the whole repository in its three seconds. That run spent {n:action.linux.step_timed_out} to answer nothing. The action now runs `sci index` first, the terminal command, which has ten minutes; the two commits of the change then start from that index and read only what differs.
- **As it is now (`@v3`), both runners answer `WARN` and name the two functions**, on the base that excludes the unreadable files: {n:action.linux.step} for the whole step on Linux, {n:action.linux.index} of which for `sci index`, and {n:action.macos.step} on macOS ({n:action.macos.index}). On the base that keeps them, both answer `UNKNOWN`, with the files named.

How often a repository holds a file sci cannot read: among the Python repositories scanned for section 5 and for the launch reports whose coverage was computed in full, {n:action.elsewhere} ({n:action.elsewhere.files} of its files). This repository, in several languages and with fixtures written to be invalid, holds {n:action.unreadable}.

Depths 0 and 2 were not run on a runner. The step of the action was run at the three depths on our server (`action/check_local.py`, the released executable, the models installed from the release) on a clone of rich where a commit copies a function: `WARN` at each depth, with the probable duplicate named from depth 1 and, at depth 2, the existing functions nearest to the new code.

Not covered: the vector cache between runs, `fail-on`, a runner on a repository other than this one, and a repository so large that `sci index` needs more than its ten minutes.

## Time and memory

All times on a shared 4-core server, where other work competes for the processor.

**An agent's edit, with the MCP server already running** ({n:latency.drafts} drafts; each edit is followed by `update_index`, `find_existing_implementation` and `check_diff`):

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| The three calls, median | {n:latency.d0.edit} | {n:latency.d1.edit} | {n:latency.d2.edit} |
| The three calls, 9 times out of 10 under | {n:latency.d0.edit_p90} | {n:latency.d1.edit_p90} | {n:latency.d2.edit_p90} |
| More than depth 0 per changed function, median | | {n:latency.d1.extra} | {n:latency.d2.extra} |
| Same, 9 times out of 10 under | | {n:latency.d1.extra_p90} | {n:latency.d2.extra_p90} |
| First edit of the session | {n:latency.d0.first} | {n:latency.d1.first} | {n:latency.d2.first} |
| Server memory, largest repository | {n:latency.d0.memory} | {n:latency.d1.memory} | {n:latency.d2.memory} |

These times move with what else the shared server is doing, by about a tenth from one run to the next. The table is the campaign's run, and it came out slower than the same run on the previous build at every depth, depth 0 included, although nothing on that path had changed. So the harness was run {n:latency.ab.runs} more times right after, alternating the two builds: the three calls at depth 0 took {n:latency.ab.previous.d0.edit} on the previous build and {n:latency.ab.released.d0.edit} on this one, at depth 2 {n:latency.ab.previous.d2.edit} and {n:latency.ab.released.d2.edit}, and the median extra per changed function at depth 2 {n:latency.ab.previous.d2.extra} and {n:latency.ab.released.d2.extra}. The build is not slower; the table keeps the campaign's figures, which are slower than both later runs of the same build (`measurements.json`: `latency_ab`).

**From the command line, one process per call** (medians):

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| `check-diff` | {n:bench.d0.check_ms} | {n:bench.d1.check_ms} | {n:bench.d2.check_ms} |
| `find-existing-implementation` | {n:bench.d0.find_ms} | {n:bench.d1.find_ms} | {n:bench.d2.find_ms} |
| `compare-chunks` | {n:bench.d0.compare_ms} | {n:bench.d1.compare_ms} | {n:bench.d2.compare_ms} |
| `update-index` | {n:bench.d0.update_ms} | {n:bench.d1.update_ms} | {n:bench.d2.update_ms} |

At depth 2 a process that has new code to encode (here `update-index`) loads the encoder first; the MCP server loads it once, when it starts.

**First index at depth 2.** The index reads the first {n:index.d2.head} tokens of each function. On our shared 4-core server, with nothing else running, a cold index repeated until complete (`bench/depth_eval/index_time.py`) took {n:index.d2.shared} per 100,000 lines over the three repositories together: {n:index.d2.shared.rich} on rich, {n:index.d2.shared.sqlglot} on sqlglot and {n:index.d2.shared.peewee} on peewee, which holds about twice as many functions per line. On rented dedicated cores the encoder read the same functions at {n:encoder.tokens_per_second.8} tokens per second with 8 threads and {n:encoder.tokens_per_second.4} with 4: {n:index.d2.cores8} and {n:index.d2.cores4} per 100,000 lines for the three repositories together, {n:index.d2.cores4.peewee} for peewee alone with 4. Those two figures count the encoding alone; the rest of the index is the depth-0 index, {n:bench.index_100k} per 100,000 lines on the shared server.

The length of that head view was chosen by measurement. The first builds read 256 tokens; the same drafts were run again with 160 and 128 (`SCI_HEAD_TOKENS`), on the same server:

| Head view | First index, per 100,000 lines (slowest run) | Helper in the first 10, first 5, first | Helper first, rewriting drafts only | Nearest functions name the helper | `recommendation` sentence names the helper | Drafts that already call the helper and get a lead anyway | Blind rewrite in the first 10, first 5, first |
|---|---|---|---|---|---|---|---|
| 128 tokens (default) | {n:head.128.shared} | {n:head.128.top10}, {n:head.128.top5}, {n:head.128.top1} | {n:head.128.dup_top1} | {n:head.128.names_helper} | {n:head.128.sentence} | {n:head.128.false_leads} | {n:head.128.blind_top10}, {n:head.128.blind_top5}, {n:head.128.blind_top1} |
| 160 tokens | {n:head.160.shared} | {n:head.160.top10}, {n:head.160.top5}, {n:head.160.top1} | {n:head.160.dup_top1} | {n:head.160.names_helper} | {n:head.160.sentence} | {n:head.160.false_leads} | {n:head.160.blind_top10}, {n:head.160.blind_top5}, {n:head.160.blind_top1} |
| 256 tokens | {n:head.256.shared} | {n:head.256.top10}, {n:head.256.top5}, {n:head.256.top1} | {n:head.256.dup_top1} | {n:head.256.names_helper} | {n:head.256.sentence} | {n:head.256.false_leads} | {n:head.256.blind_top10}, {n:head.256.blind_top5}, {n:head.256.blind_top1} |

The drafts cover five helpers, of 99 to 189 tokens, so one helper moves many drafts at once: at 128 tokens the losses (helper first, helper named, leads on drafts that already call it) come almost all from one task, `rich_reuse_01`, whose 167-token helper drops from the first place to the third to fifth. The blind set has 50 distinct functions and moves the other way. We read this as no measurable difference in what is found, and a real but narrow loss in ranking at 128. The loss an agent is most likely to meet is in the one sentence it reads first. `recommendation` names the nearest existing function only from a cosine of 0.5, a threshold set with 256-token views, and the first 128 tokens of a helper sit a little further from a draft than the first 256 do. At 128 tokens the sentence names the helper for {n:head.128.sentence} rewriting drafts, against {n:head.256.sentence} at 256, names another function for {n:head.128.sentence_other} (against {n:head.256.sentence_other}), and speaks to {n:head.128.sentence_clean} drafts that already call their helper (against {n:head.256.sentence_clean}). Two of the three helpers longer than 128 tokens carry that loss: the 176-token helper of `peewee_reuse_01` is still the first nearest function of 8 of the 10 drafts that rewrite it, but below 0.5 for 6 of them, and the 167-token helper of `rich_reuse_01` is no longer first for any draft. The helper is still in the list of nearest functions the answer carries for {n:head.128.names_helper}. We kept the threshold: at 0.45 the nearest-function rule would name the helper for {n:head.128.low.helper} drafts instead of {n:head.128.low.helper_now}, but another function for {n:head.128.low.other}, and it would speak for {n:head.128.low.control} drafts that have nothing to find. This is not a corner case: {n:head.128.longer_pct} of the functions of the three repositories are longer than 128 tokens, {n:head.160.longer_pct} longer than 160 and {n:head.256.longer_pct} longer than 256. For those the index ranks on the head alone; the probabilities are not affected, they read the whole function. On dedicated cores the 256-token view fits in the limit ({n:index.d2.256.cores4} per 100,000 lines with 4 cores, {n:index.d2.256.cores8} with 8, encoding alone): `SCI_HEAD_TOKENS=256` is the better setting there, and the default is the one that holds on the slowest machine we have. The timings moved by about a tenth between two runs of the same setting ({n:head.160.shared_fast} and {n:head.160.shared} at 160 tokens), which is why 160, although under ten minutes both times, is not the default.

The shorter view moves work, it does not only remove it. A function longer than the head view needs its exact vector when it is judged, and with 256 tokens most functions were not longer. Per changed function, depth 2 now costs {n:latency.d2.extra} more than depth 0 at the median and {n:latency.d2.extra_p90} nine times out of ten; with 256 tokens it was {n:head.256.extra} and {n:head.256.extra_p90}. And the first whole-repository scan of sqlglot scores {n:memory.scan_d2_scored} pairs in its budget where it scored {n:head.256.scan_scored}.

**Whole-repository duplicate search** on {n:memory.lines} lines, peak memory of the process: {n:memory.scan_d0} at depth 0, {n:memory.scan_d1} at depth 1, {n:memory.scan_d2} at depth 2. At depth 1 the first call scored {n:memory.scan_d1_scored} of its {n:memory.scan_d1_candidates} candidate pairs in {n:memory.scan_d1_seconds} and the second call all of them. At depth 2 the first call scored {n:memory.scan_d2_scored} of {n:memory.scan_d2_candidates} in {n:memory.scan_d2_seconds} and marked its answer incomplete; a second call reached {n:memory.scan_d2_scored_again}. A repository of that size is not covered in one sitting at depth 2: depth 1 is the level for a whole-repository pass, depth 2 for search and for the functions of a change.

## What went wrong on the way

- **The first depth-1 model failed its audit.** It never flagged a costly function: its cost model had been trained with code vectors and was served without them. A cost model trained without vectors replaced it and passed. Since then a candidate must beat the core on the tuning split before the audit split is opened, a check that was missing. The failed report is kept beside the passing one.
- **The first measurement campaign was killed for memory.** The cause was not the models: since v3.1 the first duplicate search after an index kept a private copy of every analysed module, {n:memory.scan_d0_v31} on {n:memory.lines} lines. Sharing the modules and bounding their cache brought it to {n:memory.scan_d0}. The figures on this page come from the campaigns run after that fix.
- **More than half of the core's cost alerts on a real library were not costs.** Reading every alert on rich by hand: {n:cost.rich.before} alerts, {n:cost.rich.harmless_before} of them harmless (a test such as `index in (5, 6)`, a slice like `text[position:start]` that cuts a new piece on each pass, a `list(...)` around a value the loop has just made). The core now withholds these three patterns and reports {n:cost.rich.after} alerts on the same code; one real but minor alert went with them, in a demo script, because a name bound at module level is treated as changing. It still reports the copy of a container that does not change inside the loop, and the quadratic cases where a loop copies what it carries.
- **The first repository scans still listed alerts that were not costs.** Reading the reports written for other people's repositories showed five more patterns: a string started again at each pass of the loop and then extended, a `bytearray` extended in place, an array read with one index per axis (`grid[:, k]`), a dictionary or an f-string whose colon was taken for a slice, and a slice of a list that the loop had just made. The core no longer raises them. On {n:cost.scans.repositories} repositories ({n:cost.scans.lines} lines of Python) the alerts went from {n:cost.scans.before} to {n:cost.scans.after}. The {n:cost.scans.removed} removed alerts that the scans list were read one by one, {n:cost.scans.opened} of them in their file: a first version of the rules had also removed {n:cost.scans.lost_first} real repeated copies, the rules were narrowed and both are reported again. What remains is still a list of leads: the database and network alerts go by the name of the call, and a static rule does not know how large the data is.
- **With a real agent, the first search of a depth-2 session came back empty.** The search loaded the encoder inside its own time budget; on a cold or busy machine it ran out of time and answered `UNKNOWN`. The server now loads the encoder in the background when it starts, and a call that cannot wait answers without it and says so. The same trials showed an agent passing `depth: 1` to a server configured for depth 2, because the parameter's description said "defaults to 1"; the description now says to leave it out. And the first count of "the agent read a probability" was zero everywhere because the harness did not record the answers; it does now, and the trials above were run again.
- **At depth 2 a repository scan first scored {n:scan.d2.pairs_before} pairs in its budget**, because each pair waited for its exact vectors. Scoring first the pairs whose vectors are cached brought it to {n:scan.d2.pairs_after}. That was with 256-token head views; with the 128 of the release fewer exact vectors are in the cache after the index, and the first call scores {n:memory.scan_d2_scored}.
- **The first depth-2 index was too slow for the rule we had set.** Reading 256 tokens of each function took {n:head.256.shared} per 100,000 lines on the shared 4-core server over the three repositories, against a limit of ten minutes. Our first account of it gave rich and sqlglot and left out peewee, the densest of the three and the slowest. Another runtime for the same model, ONNX Runtime, read the same functions {n:history.other_runtime.gain_pct} faster: not enough, and not worth a native dependency. Reading {n:index.d2.head} tokens brought the index to {n:index.d2.shared} with the same helpers found ([time and memory](#time-and-memory)).
- **The first rehearsal of the installation failed on two repositories of three.** It was run late, on the build every figure had been measured on until then, and following the Install page: the first search of the agent answered in {n:install.before.rich.first} on rich and ran out of its 3 s on peewee and sqlglot (`docs/research/data/v3.2/install_rehearsal_first.json`). Five defects were behind it, none of which a benchmark had met, because each harness indexed the exact revision it measured, under the default rules. The index command printed on the page lacked a parameter and failed. `sci init` wrote a rules file, and a call under rules that are not committed did not reuse the index of `HEAD`, so it read the whole repository again within 3 s. Every commit left the index behind in the same way, until someone indexed again. A call that ran out of time said so and nothing else. And the rules file selected `*.sql` and `*.prisma` files, which no frontend reads: on a repository holding one such file, every check answered `UNKNOWN` for incomplete coverage. Now `sci init` builds the index itself and selects only what is read; a call starts from the index published last and reads again only what changed; a call that still runs out of time says which command to run; the server sends the agent a short description of when to call which tool; and `sci index` refreshes the index from a terminal. Sections 2, 4 and 6, the times and the memory figures were measured again on the build that has these changes.
- **The GitHub Action had never run on a runner before the release, and its first runs answered nothing useful.** It needs the release to exist, so it had only been tried locally, step by step. On real pull requests it first answered `UNKNOWN` with a summary that hid both the cause and the finding, then timed out on Linux where macOS answered. Both are corrected in the action, without a change to the engine (section 7).
- **The first count of what the search showed the agents was too generous by one function.** It matched names loosely, so `_split_text`, the private function behind rich's `split_text`, was counted as the helper itself: {n:agents.read.previous_loose} trials of 20 on the previous build, where an exact match gives {n:agents.read.previous_exact}. The counts in section 4 match names exactly and give the private function apart.
- **The first lists of probable duplicates were dominated by one-line twins and test functions.** The order was changed (production first, shared vocabulary, larger functions first) and the hand review above was redone on the final order.

## Limits

- The learned models judge Python only.
- The pair model recognises copies that were edited; two independent writings of one need often escape it at depth 1.
- The probability is calibrated on benchmark clones and is optimistic on real code.
- The learned cost model adds little on real changes, and the core's cost rules are noisy on small repositories: of {n:field.costly.read} alerts read on {n:field.repositories} repositories, none was worth reporting to a maintainer.
- The `recommendation` sentence of `check_diff` is advisory and the verdict does not depend on it. In the one live trial where it named the right helper under a passing verdict, the agent kept its duplicate. `check_diff` also compares a new function with its three nearest only, so the sentence can reach a function that already calls the right helper when that helper is the fourth.
- Depth 2 needs a first index that takes minutes on a large repository ({n:index.d2.shared} per 100,000 lines on a small shared server, {n:index.d2.shared.peewee} for code as dense as peewee's), and about {n:latency.d2.memory} of memory for the server.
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
