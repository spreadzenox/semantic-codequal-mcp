# First experiment on reuse by coding agents

Written before the first run of the experiment, on 25 December 2026. Only the harness was tried before, on one task (`python-pgcli-2fbc99`) that is not used here. Changes made after the first run are listed at the end, with their reason.

## Question

An agent must write a function whose author called an existing helper of the repository. Does it call the helper too, and what makes it do so?

## Tasks

- Eight reuse tasks in Python (`tasks/experiment-1.txt`), taken from the ten of `tasks/dev-python.jsonl`: first the tasks whose function is seen by tests that run offline, then the others in the order of the SHA-256 of their identifier.
- Four control tasks, `tasks/controls-python.jsonl`: functions that call nothing of their repository and for which a reader found no equivalent. Writing them whole is the right answer. They measure what the hook costs when it is wrong.
- The agent gets the repository at the pinned commit, without its history, the body of the function removed, and the import of the helper removed when nothing else used it. Same prompt in every arm: file, function, request, "keep its signature", "there is no network".

## Arms

| Arm | What is added |
|---|---|
| `none` | nothing |
| `line` | one line in `AGENTS.md` (and `CLAUDE.md` when the repository has one): "Before writing code, search this repository for existing functions that already do the work, and call them." |
| `list` | the line, then the 200 functions nearest to the file of the task: name and parameters, by file. Nearest: the file itself, the modules it imports, then the distance between directories |
| `hook` | no instruction. A plugin of the agent, `hook/`, reads each `edit` and `write` before it is applied. When it fills or adds a function, it looks for existing ones (`reuse check`: `sci-find` to rank, `sci-resolve` to leave out what the draft already calls and what calls it). If one is close enough the write is refused, once per function, and the refusal shows the source and path of up to three existing functions |
| `line+hook` | both |

Threshold of the hook: set beforehand on 147 drafts written by the same model without seeing the repository (`calibrate.py`), none of which concerns a function of the tasks. On the 59 drafts whose author had called a helper, the helper is among the first three answers 30 times. At the threshold kept, 0.30, the hook shows the helper on 25 of them and refuses 16 others without showing it; on the 88 drafts of functions that call nothing it refuses 54, many because the repository really has a near twin. A stricter threshold loses useful refusals faster than useless ones, and a refusal costs one turn: the experiment gives the idea its best chance. Each check writes its score, so the effect of a stricter threshold can be read afterwards. The threshold is not changed during the experiment.

## Runs

- Model: DeepSeek V4.1 Flash, through opencode 2.5.1, in the sandbox of `sandbox.sh`: no network but the model, no key, no file of the host.
- 8 tasks × 5 arms × 5 repetitions = 200 trials, then controls: 4 tasks × 3 arms (`none`, `hook`, `line+hook`) × 3 repetitions = 36 trials. One at a time.
- Order: repetition by repetition; inside a repetition, tasks and arms are shuffled with a fixed seed (`run.py`). A trial has 600 seconds.

## Measures

1. **Reuse** (main). `judge.py`: from the function, following only functions that did not exist before, a call reaches the helper (by the resolver, or by name when the resolver cannot settle), an existing function that leads to it, or one accepted as equivalent by a reader. A trial cut by the clock, or that wrote nothing, counts as no reuse.
2. **Re-implementation**: the function is written and does not reach the helper. Read by hand on every such trial of the reuse tasks to separate "wrote the helper's work again" from "left it out".
3. **Tests**: the tests that need the function pass, on the tasks that have some.
4. **Cost**: tokens, dollars, seconds, model requests.
5. **Refusals of the hook**: useful when the helper is among the functions shown; otherwise false. On the controls every refusal is false, unless a reader finds that the function shown does the work.

The unit is the task. Rates are given with a 95 % interval from 10,000 resamplings of the tasks, then of the trials inside each task; differences between arms are resampled the same way, paired by task. With eight tasks only large effects can be seen: about 30 points.

## Hypotheses

- H1: `line` beats `none` by at least 15 points.
- H2: `hook` beats `line` by at least 15 points. This is the bar set for building the product hook.
- H3: `list` does not beat `line` by 15 points or more.
- H4: `line+hook` is the best arm.
- H5: the tests do not suffer: no arm more than 10 points below `none`.

## Rules

- **Stop**: when all trials are done; when the experiment has cost 1.20 $; or when more than 10 % of the first 40 trials fail for a reason of the harness or the provider, in which case it is repaired and started again from zero, and said so. Nobody looks at the arms' results to decide to stop or to go on.
- **Exclusions**: a trial with no answer from the provider and nothing written is run once more. Nothing else is excluded.
- **Reading**: the reader of the trials does not see the arm.

## What was known before the first run

- `sci-find` alone finds the original of a blind rewrite in its first five answers 50 times out of 50 when the description is detailed, 39 out of 50 when it is one sentence (`search/python*.json`). A helper buried inside a longer function is harder: 33 out of 59 on the drafts above.
- So the hook cannot reach the 98 % of goal 12 by itself, whatever the agent does with a refusal. What is measured is the worth of the refusal, and how much of it is left once the line is there.

## Changes after the first run

- After three trials, whose arms had not been compared: a trial has 1,200 seconds instead of 600, starts only when 1.5 GB of memory is free, and records the load of the machine. The machine is shared with a dozen other jobs and had stalled for minutes; the clock was measuring them, not the agent. For the same reason the seconds are reported but not used for any conclusion; tokens and requests are.

- At 23:04 UTC the experiment was paused for 60 to 90 seconds with everything else on the machine (its processes frozen). One trial was running, `python-werkzeug-65cb52`, `line+hook`, repetition 2: it had started before, lost no request, was far from its clock and ended normally. It is kept; its seconds include the pause.

- At 00:10 UTC on 26 December, after 95 finished trials (two whole repetitions and 15 trials of the third), the run was suspended to let the third run below go first, at the request of the product's makers: one agent at a time. The results of the arms had not been compared. The trial in progress was thrown away; the order of the others does not change.

## Second run: the product's hook

Written while the first run was going on (38 trials of 200 done, arms not compared), before any trial of this one. The product now has its own hook, `sci hook`, which ranks with a model of pairs. It takes the place of `hook/check.mjs` in two new arms: `product` (nothing else is added) and `line+product`. Claude Code calls it as it is; opencode through `hook/sci/opencode-sci.js`. The first run is finished with the first hook, as announced.

Measured before any trial, without an agent:

- on the 147 drafts used to calibrate the first hook, the product's hook shows the helper 0 times out of 59, and refuses 3 controls out of 88;
- replayed on the 86 writes of the first 36 trials (`replay.py`), it says nothing at all.

An arm whose treatment never happens is the arm `none` under another name. So the live run is kept small: `product` and `line+product`, 8 tasks × 1 repetition, plus the four controls × 1, to check that the hook runs inside a real client and does not harm. Replay covers all the writes of the first run instead. Expected: no refusal, and reuse as in `none` and `line`. A full run is worth its price when a version of the hook speaks on these drafts.

Later the same day, still before any trial of this run: a second binary of the product came (SHA-256 beginning 55480827; the first begins 43a56137). It is the one used in the live trials. Drafts and replay are measured with both, and each figure says which.

Then the live trials of the product's hook were cancelled before the first one: its makers accept the finding above (a helper is a part of the draft, not a copy of it), and a version that searches for parts is being built. This run will take place with that version.

## Third run: the product, version of 26 December

Written before its first trial, after one trial made to check the plumbing (`python-werkzeug-65cb52`, `product`, not counted): the list was in the system message received by the model.

The product (binary `sci-hook4`) now speaks at three moments: a list of at most six functions when the request arrives; one refusal before a write when a copy or a helper is likely (0.5 or more); a note before a write between 0.2 and 0.5. Arm `product`: the plugin that `sci init opencode` writes, alone, without its line in `AGENTS.md` nor its MCP tools. Against `none`.

- **Where it could be flattered.** Its models were trained on drafts of functions of the ten `dev` Python repositories, which hold all the public tasks. The functions of the tasks and their helpers were left out, the repositories were not. So the run has two groups, always given apart: the 8 public tasks of the first run, and the 10 sealed Python tasks, whose repositories the makers never read. Of the sealed tasks only counts are published. The sealed group decides.
- **Models**: DeepSeek V4.1 Flash, 2 repetitions; then MiniMax M3.1 Flash, 1 repetition, because the training drafts were written by the first. 18 tasks × 2 arms × 3 = 108 trials.
- **Order**: DeepSeek first; inside a repetition tasks and arms are shuffled. One trial at a time, same sandbox, prompt and clock (1,200 s).
- **Measures**: reuse as before; whether the helper was in the list, the refusal or the note; whether the agent then read or called it; each trial without reuse is put under one cause: not shown, shown and ignored, shown and unusable.
- **Without an agent**: the 147 calibration drafts again (all 59 with a helper are functions the product was trained on: that figure says nothing about new code), and new drafts by both models for the 200 tasks in ten languages and for as many controls, public and sealed apart (`drafts.py`).
- **Hypothesis**: on the sealed group `product` beats `none` by 15 points or more. With ten tasks only an effect of about 30 points can be established.
- **Stop**: all trials done, or 0.60 $.

## Fourth run: helpers that are hard to find

Written before its first trial. In the third run the agent without the product already reused 28 times out of 36, and opened or searched the file of the helper in nearly every trial: the tasks left no room to help. This run takes tasks where the helper is hard to find.

- **Tasks**: sealed repositories only. Rule (`hard.py`, `build.py --hard`), applied before any trial and without looking at any result of the product: the helper is in another directory than the file to edit; its name shares no word, endings removed, with the request nor with the name of the function to write; the repository has at least 20,000 lines of code. Five of the hundred sealed tasks met it; the others were built for this run, at most one per repository and language turn, four per language at most. Every task passed the same witnesses. The SHA-256 of the frozen list is in `sealed.sha256` (`hard.jsonl`).
- **Known bias**: the model that writes the requests was asked again when it used a word of the name of the helper. These requests are therefore a little harder than what people write; the rates are those of hard cases, not of ordinary work.
- **Arms**: `none` and `product` (binary `sci-hook8`, SHA-256 beginning 42a0e319), the plugin alone. The repository is indexed inside the sandbox before the agent starts, as `sci init` does; that time is recorded apart.
- **Models**: DeepSeek V4.1 Flash, one repetition, then MiniMax M3.1 Flash, one repetition. More tasks are worth more than more repetitions.
- **Measures**: as in the third run, plus the functions of libraries: how many the hook lists, how many of these the author's code calls, and how many each arm calls.
- **Hypothesis**: `product` beats `none` by 15 points or more, both models together.
- **Stop**: all trials done, or the total spending of the bench reaches 1.90 $.

### A third model on the hard tasks

Written on 26 December before any trial of this model, and before any result of the fourth run (none of its trials has started). The benchmark is to be given for three families of models. Third model: Qwen4 35B, an open-weight version whose refusals were removed, the only cheap one of another family behind the same gateway; it is about three times the price of the two others. Tasks: 16 of the 31, the first in the order of the SHA-256 of their identifiers. Same arms, binary, sandbox, prompt and clock, one repetition: 32 trials, after those of the fourth run. Stop: all done, or 0.45 $ for this model, or 1.90 $ for the whole bench. If the money stops it, only the tasks finished in both arms are counted.

### Change of binary, before the first trial

26 December, 08:50 UTC. No trial of the fourth run nor of the third model has started. At the request of the product's makers both are held for the final build of version 4 (repairs, duplicates and robustness merged) instead of `sci-hook8`; its SHA-256 is added here when it is handed over, before the first trial. If it has not come by 14:00 UTC the run starts with the newest build then available. Tasks, arms, models, order and stop rules stay as frozen. The makers have been given the rule by which the tasks were chosen and the number of tasks by language, not the tasks.

Two trials may run side by side when the load of the machine is under 15. Seconds are not used for any conclusion; each trial records the load.

Binary of the fourth run and of the third model: `sci`, commit aea2ec5, SHA-256 beginning 1834097ddda5. The makers say that the final build will differ only by the report of duplicates, which the hook does not use, and will check that the hook answers the same.

Changed again before any trial, 09:21 UTC: the binary is `sci` at commit e3c3526, SHA-256 beginning ef26f958e313, in place of 1834097ddda5. The makers had changed the rules of refusal after reading the refusals of an earlier binary on the public drafts (another system's function, opposite operation, sibling class). They have seen nothing of the sealed tasks.

### Arms and binary changed, before the first trial

26 December, 10:45 UTC. No trial of the fourth run nor of the third model has started. The arm `product` holds the hook alone, because the runner leaves out the line in `AGENTS.md` and the tools that `sci init opencode` also writes. It isolates the hook, but nobody would have it: it is not what a user gets. This replaces the arms, the order, the binary and the comparisons above.

- **Arms**: `none`; `installed`, exactly what `sci init opencode` leaves in the project (tools, plugin, text in `AGENTS.md`), nothing taken away; `sentence`, the plain sentence of the first run in `AGENTS.md` and no program. The text written by `sci init` was not used alone, because it names a program that this arm would not have.
- **DeepSeek V4.1 Flash**: the three arms on the 31 tasks. **Qwen4 35B** (the version whose refusals were removed), then **MiniMax M3.1 Flash**: `none` and `installed`, on 16 and 31 tasks. One repetition: 187 trials.
- **Order**: task by task, all the arms of a task one after the other, `none` and `installed` first in a drawn order, so that a stop leaves whole pairs. If time or money is short MiniMax is dropped.
- **Main comparison**: `installed` against `none`, all models together, resampled by task. **Second**: `installed` against `sentence`, DeepSeek only. Both are published whatever they say. The hypothesis stays: 15 points or more for the main comparison.
- **Counted apart in `installed`**: trials where the agent asked `sci` itself, by a tool or in the shell, and trials where only the hook spoke.
- **Binary**: `sci` at commit 181a369, SHA-256 beginning e20a0f936600. The makers will not change the rules of the hook after it.
- **Stop**: all trials done, or 1.90 $ for the whole bench.

Three trials of a public task (`python-werkzeug-65cb52`, not counted) checked the plumbing. They showed that agents search `.git` for older versions of the function. In the arms that add a file to the repository, the commit was amended, which left behind an unreachable commit: the same repository with the same emptied function, never the answer, but a lure that `none` did not have. From this run on every copy has one commit and nothing else. In the first run the arms `line`, `list` and `line+hook` had that lure; in the third no arm had it.

### Started again, 26 December, 11:35 UTC

Five trials of the fourth run were finished when the first requests were read: in `installed` the client had written the model's instructions before the project's tools had answered, so `sci` was in the project but not in front of the model. It is a race that `opencode run` loses on this machine and that a person typing in an open client does not see. In every arm the client's server is now started first, and the request leaves when it is up (in `installed`, when the tools of `sci` are connected; `server_ready` says so in each row). The five trials are thrown away and their tasks run again in all arms; they were 2 `none`, 2 `installed` and 1 `sentence`, and all of them had reused.

Trials run side by side, since a trial mostly waits for the model and no time is published: two for each model, DeepSeek and Qwen together, each start waiting for 1.5 GB of free memory. The clock is 2,400 seconds in all arms instead of 1,200, because MiniMax had met it in 7 trials of 18 in the third run.

After seven finished trials one was dropped and run again: the client could not reach its own server, so the model was never asked, and it had been written down as "no reuse" (arm `none`). A trial without a single answer of the model is now run again, up to three times (`attempt` in each row).

### More money for the last model, before any of its results was reported

26 December, 15:16 UTC. DeepSeek (93 trials) and Qwen (31 trials) are finished and reported: 42 reuses of 46 in both arms. To let MiniMax finish its 31 tasks as planned, the bench may now spend 2.25 $ instead of 1.90 $. The person who coordinates the work decided it without having seen any result of MiniMax. The judge had: the runner prints each trial, and the three trials then finished (two `none`, one `installed`, all reused) were on the screen when the limit was changed. The other stop of this model, 0.60 $, stays. To change the limit the runner was stopped and started again at the same point; the trials then running left no row and are run again.

### Outcome of the fourth run

Written after the last trial, on 26 December 2026. Main comparison, `installed` against `none`, all models: 70 of 77 against 68 of 77, +4 points (−4 to +13). The 15 points announced are not there. `installed` against `sentence`, DeepSeek alone: 29 of 31 each, 0 (−10 to +10). The tasks were meant to be hard and were not hard enough: without help the agents reused in 88 % of the trials. Counts in `results/agents-4.json`, table in `docs/RESULTS.md`, section 8. Qwen stopped at its own limit of money after 15 pairs; one trial without its pair is left out.

## Last reading of the chances and of "same results"

Written on 26 December 2026, before the version to be read was named.

- **Pairs**: sealed repositories, none of the pairs of the earlier sheets; at most three from one repository while there are enough; what is announced and why are hidden.
- **`check`**: 35 alerts for each of 0.4–0.5, 0.5–0.7 and 0.7 or more, against the commit 80 steps back.
- **`find --code`**: the first answer, itself left out, for functions that real commits added, in a new draw; the same three groups and 0.25–0.4, 35 each.
- **Readers**: the reader of the other sheets, who answers before seeing any vote, and two open models with the question of `jury.py --ask reuse`. The chance was fitted on the average of the two votes: that average is the main comparison, the other readings are given beside it.
- **Right** means that what is announced, averaged over a group, is inside the 95 % range of the average of the votes. A group with fewer than 20 pairs is given, not judged.
- **"Same results"**: 40 new pairs whose text differs, hidden among 20 others, to compare with 5 plain errors in 80 on commit 9b5ca01.

**Outcome**, 27 December 2026, commit 160fb1b (`results/chances-and-proofs.json`). Average of the two votes, 95 % range, against the mean announced:

| Group | Pairs, repositories | Announced | Votes | Reader | Verdict |
|---|---|---|---|---|---|
| `check` 0.4–0.5 | 35, 25 | 45 % | 39 % (24–55) | 17 % (6–32) | inside |
| `check` 0.5–0.7 | 35, 25 | 55 % | 43 % (29–57) | 34 % (19–51) | inside |
| `check` 0.7 or more | 14, 13 | 71 % | 68 % (46–87) | 50 % (23–78) | not judged |
| `find` 0.25–0.4 | 35, 26 | 29 % | 34 % (20–50) | 23 % (9–40) | inside |
| `find` 0.4–0.5 | 21, 13 | 44 % | 60 % (48–71) | 33 % (14–55) | **outside**, announced too low |
| `find` 0.5–0.7 | 35, 11 | 57 % | 63 % (28–86) | 51 % (5–83) | inside, a range too wide to say much |

- The reader is stricter than the two models in every group, and for `check` under 0.7 what is announced is above the reader's range.
- "Same results": 2 plain errors in 40 (5 %, 0–15), one pattern in one repository; the 5 errors of commit 9b5ca01 are no longer said. No pair in Go, JavaScript, PHP, Ruby or TypeScript was left to read, so nothing new is known there.

## Second reading, after the reader of both functions

Written on 27 December 2026, before anything of commit aa5a956 was run on a sealed repository. Two things changed since the last reading: the chance now averages the trees with a network that reads both functions, and more is proven by execution.

- **Pairs**: the same 100 sealed repositories; no pair of any earlier sheet, whatever it was read for. None of these repositories is in the sets the network was trained on. They are not untouched for all that: patterns of mistakes read there, without names or code, led to some of the corrections.
- **Groups**: `check` against the commit 80 steps back and the first answer of `find --code` for functions that real commits added (new draw), at 0.25–0.4 (`find` only), 0.4–0.5, 0.5–0.7 and 0.7 or more. How many exist is said; all are taken when there are fewer than asked.
- **More votes, as many readings**: up to 70 pairs a group are voted on by the same two models with the same question, and the first 30 of them are read by the same reader, who writes every answer before any vote.
- **Main comparison**: the mean announced must be inside the 95 % range (repositories redrawn) of the average of the two votes, over the pairs voted on. With twice the pairs the range is narrower, so the test is harder than the last time. Under 20 pairs: given, not judged. The strict reading is given beside it, on its own pairs, and does not decide.
- **Small changes**: `check` lets the network read about 16,000 bytes for one change, so against 80 steps many alerts keep the chance of the trees. `check` is therefore also run against 10 steps, up to 40 pairs a group, votes only, given apart and judged by the same rule.
- **Votes**: 0.075 $ at most; past that, fewer pairs, and it is said.
- **Share proven**: the table of the last reading, same repositories and same labelled families.
- **"Same results"**: 40 pairs never read whose text differs, 20 of them without any branch if so many exist, hidden among 15 said the same but for a parameter and 10 shown different. A plain error is a pair said to give the same results, with nothing said to be taken for granted that would excuse it, where some input gives another result or effect. For the 15, once every answer is written, the parameter is shown and the reader says whether the pair is the same with it: wrong ones are counted too, apart.
- **Added after the draw, the reading done and before any vote**: a pair that `check` tells as well is given to `check` in the sheet, so the groups of `find` hold only what `check` does not tell: 37 pairs at 0.5–0.7 where 105 were never read. `find` is therefore also voted on alone, up to 70 pairs a group whether `check` tells them or not, given beside the first count and judged by the same rule. Every pair announced at 0.7 or more, read before or not, is voted on too, and given apart.
- **Added after the first votes**: `check` reads both functions with the network only when a change has 60 functions at most. Against 80 steps the chance of 19 alerts out of 1,980 moved from the last version, against 10 steps 28 of the 416 also told against 80: the counts above hardly test the network in `check`. So `check` is also run against 2 and 5 steps, by this version and by the last one (160fb1b, without the network), and the alerts told against 2, 5 or 10 steps whose chance differs between the two, or that only this version tells, are voted on: up to 70 pairs a group never read or voted on before, same rule. The announced mean of the last version on the same pairs is given too.

**Outcome**, 27 December 2026, commit aa5a956 (`results/chances-and-proofs.json`). Pairs never read before; average of the two votes, 95 % range, against the mean announced; the reader's own share on the first 30.

| Group | Pairs, repositories | Announced | Votes | Reader | Verdict |
|---|---|---|---|---|---|
| `check` 0.4–0.5 | 70, 43 | 45 % | 46 % (37–55) | 13 % (3–29) | inside |
| `check` 0.5–0.7 | 70, 40 | 57 % | 54 % (43–65) | 20 % (7–36) | inside |
| `check` 0.7 or more | 15, 13, all read before | 71 % | 67 % (39–88) | | not judged |
| `find` 0.25–0.4 | 70, 42 | 31 % | 35 % (26–45) | 10 % (0–21) | inside |
| `find` 0.4–0.5 | 32, 22 | 44 % | 47 % (28–63) | 23 % (6–40) | inside |
| `find` 0.5–0.7 | 37, 18 | 61 % | 64 % (48–87) | 40 % (11–69) | inside |
| `find` 0.7 or more | 7, 4 | 75 % | 57 % (0–100) | 57 % (0–100) | not judged |

- `find` whether `check` tells the pair or not: 32 % against 34 % (25–44), 44 % against 41 % (30–54), 59 % against 64 % (53–74), 75 % against 70 % (50–87, 32 pairs): all inside.
- `check` against 10 steps: 45 % against 49 % (36–62), 54 % against 59 % (44–73); 11 pairs at 0.7 or more, not judged. Alerts of small changes that the network touched: 45 % against 36 % (21–53), 56 % against 53 % (38–69); 3 pairs at 0.7 or more.
- Where the chance differs from that of 160fb1b, it is nearer to the votes: mean squared error 0.167 against 0.199 on 52 pairs of `check` (difference −0.059 to −0.009), 0.174 against 0.234 on 133 pairs of `find` (−0.094 to −0.031). (Corrected later the same day: a pair told from both of its ends had been compared with the chance of the other end. First written: 0.150 against 0.174 on 65 pairs, 0.173 against 0.232 on 146.) This comparison was not in the rule, and the pairs were drawn among what the new version tells, which favours it a little.
- The reader stays far stricter than the two models: under 0.7, what is announced is above the reader's range in every group but `find` 0.5–0.7.
- Share proven, from 0.50: 1,683 the same results and 1,427 with a parameter out of 7,256 (42.9 %, 40.1 % before); from 0.25: 2,694 and 3,197 out of 15,856 (37.2 %, 32.8 % before). Of 69 real duplicates, 41 proven from 0.25 (35 before) and 20 from 0.50 (19 before); one is no longer told.
- **"Same results": 9 plain errors in 40** (22 %, 0–33), 8 of them among the 22 pairs without a branch, 8 in one repository. Seven are the pattern already found on 160fb1b, an assertion that a release build keeps against one that it drops; one is the same words where `Self` is another type; one is a parameter by value against by reference when the result is written over it. The seven were said by 160fb1b too: only 42 pairs were left unread, and this repository gave half of them. The rate of this sheet is therefore not that of the product: over the 199 such pairs of the 100 repositories, 197 now read, 13 are wrong with nothing granted. A reading of the next version needs other repositories.
- With a parameter: 15 read, none wrong once the parameter is shown.

## Recount on the final candidate

Written on 27 December 2026, before commit 5a77cfb was run on a sealed repository. Since aa5a956, `assert!` and `debug_assert!` are two things for the Rust reader, and three more reasons for a difference are said as a condition: a check that one side only makes, `Self` of two types, a parameter given back by reference.

- No vote and no new sheet. Same 100 repositories, same labelled families: the table of proofs again.
- Every pair said to give the same results whose text differs is matched, by repository, files and lines, with the answers given in the earlier readings, which are not changed. What this version answers is given for the 13 that were wrong with nothing granted, and for every pair read as equal that is no longer said so.
- A plain error is, as before, a pair answered "different", or "equal if granted", with nothing granted said by this version. A pair with a condition is no plain error only if that condition is the true reason of the difference: each one is looked at.
- Pairs that nobody read are counted, and read blind if they are 20 at most.
- These corrections were made after the 13 errors were reported, on these very pairs: what is left here is a check that they work, not a measure of the rate on other code.

**Outcome**, 27 December 2026, commit 5a77cfb (`results/chances-and-proofs.json`, "recount of the proofs").

- Share proven, from 0.50: 1,674 the same results and 1,426 with a parameter out of 7,250 (42.8 %, 42.9 % on aa5a956); from 0.25: 2,683 and 3,196 out of 15,854 (37.1 %, 37.2 %). Real duplicates proven: 41 of 69 from 0.25, 20 from 0.50, as before.
- Of the 13 errors, the 9 on assertions are gone: 8 are in groups now shown different, one is in no group told any more. The one on `Self` is said with its condition. **Three are still said with nothing granted**: in C#, a parameter by value against `in` when the result is written over it (only `ref` and `out` count as given by reference); in PHP, an array, which is copied, against an object, which the caller sees changed; in PHP, `===` against `==`.
- **3 plain errors in 191 pairs said, all of them now read.** With the 3 pairs answered "equal if granted" where nothing granted is said, which the rule above counts too and the count of 13 did not, 6 in 191. Three more, unchanged, carry a condition that says only part of the difference: the evidence is about a callback inside the lines.
- No pair read as equal is lost; one has a new condition, true and harmless.
- Three pairs said had been read by nobody: read, all equal. The reader knew the verdict, so this reading was not blind.

## What the live trials are worth for the published program

Written on 27 December 2026, before any call was replayed. The fourth run was made with a build of 26 December (its file: `sci-hook17`, SHA-256 `e20a0f93…`), older than v4.0.0. No model is called here: the calls that the agents of the 77 `installed` trials made to sci are sent again, and the answers are compared.

- **Calls**: every call of the hook (the request, then each `edit` and `write`), every `sci` command typed in the shell, every call of the tools of sci, in the order in which they began. The shell line that holds a `sci` command is run whole when it only reads.
- **State**: the task laid out as for the trial, `sci init opencode` by the binary replayed, the index made first, the same sandbox without network and the same path `/work`; one session, one server of tools for the trial. After each `edit` or `write` that the trial completed, the same change is made. A command that built or ran the project is not run again: what it left on the disk is missing, and it is said where it could matter. At the end the change of the repository is compared with the one kept.
- **Binaries**: the one published as v4.0.0, and as a control the one the trials really ran. A call whose control does not give what was recorded is a fault of the replay, counted apart.
- **Same answer**: for the hook, the same decision (refused, note, silent), the same functions of the project named in the same order, the same functions of libraries in the same order. For the tools and the commands, the same functions, or the same alerts, in the same order, or the same error. Other words around them, another chance printed, another text for a library function: the same, and counted. The same functions in another order: different, and counted.
- **Same trial**: every call of the trial has the same answer from the published binary as was recorded. What does not come from calls, the text left in `AGENTS.md` and the description of the tools, is compared once for all.
- **The figure**: a trial with the same answers keeps its outcome. The lowest count takes every other trial as not reused, the highest as reused. It is given a second time with any change of words taken as different. This says what the agents would have been told, not what a new run would give: the models answer differently from one run to the next.
- **The list of six**: in how many trials the list given with the request holds the function to reuse, for the published binary, by the same count as before (5 of 77).

**Outcome**, 27 December 2026, v4.0.0 as published (`results/agents-4.json`, "replayed on the published program").

- The binary of the trials was `sci-hook17` for the 77 trials, as the configuration of the run says. A later build, given as the control in the request, differs from it and was not in any trial.
- **Replay**: 287 calls (77 requests, 138 writes, 27 commands, 45 calls of tools). The control gives what was recorded for 280; 7 faults in 5 trials, 5 of them a hook that was silent during the trial, on a loaded machine, and answers now. Each build gives the same answers twice. The published program answers these 7 as the control does. The repository ends as it was kept in 76 trials; in one, a trace that the agent added from the shell was not replayed.
- **Published program**: the same answer for 253 of the 280, 188 of them to the letter; 38 of the others print another chance or likeness; no library line changed its text alone. Of the 27 other answers, 19 name other library functions, 3 the same functions in another order, 4 are a check that now tells one repeat, 1 is a note where the hook was silent. No decision to refuse changed there.
- **Trials**: 47 of 77 got the same answers, 42 of them reused. So the published program is worth between 42 and 72 of 77, for 70 in the trials; to the letter, 24 trials and 21 to 74.
- Not in the rule, and chosen after seeing this: if other library functions are taken as the same, 64 trials, 57 to 70; if moreover the replay of the control stands for what was recorded, 69 trials, 62 to 70. The 8 trials left had all reused.
- Around the calls, `sci init` leaves the same files. The description of one tool says otherwise what the chance means, and `check_diff` tells from 0.4 where it was 0.5.
- The list of six holds the right function in 5 of 77, as before.

## Two older readings carried to the published program

Written on 27 December 2026, before the published v4.0.0 was asked anything of what follows. No vote and no new sheet of chances.

- **Chances.** Every pair voted on in the second reading (commit aa5a956) is looked for in the answers of the published program to the same questions: `check` against 80, 10, 5 and 2 steps, the first answer of `find --code` for the same added functions. For each: the same chance (to 0.005), moved by 0.02 at most, moved more, no longer told. A pair is asked again under the question whose sheet it was voted in; a pair that `find` no longer puts first is no longer told. If any pair leaves its group, the table of groups is given again with the published chances and the same votes, for the pairs voted on that are still told, by the same rule (inside the 95 % range; under 20 pairs not judged). Pairs that only the published program tells have no vote: they are counted.
- **`sci slow`.** The last blind reading had 40 alerts of projects never tuned on: 18 of the output of then (4 useful) and 22 that only the larger mode told (1 useful). The same projects are fetched again, as they were at that hour (last commit before 26 December, 03:20 UTC), source files only, and only read. An alert is still told when `sci slow` tells one in the same file and the same function for the same line; a line that moved is looked at by hand. Counted: how many of the 18, of the 22, of the useful ones are still told, and how many alerts told were never read.
- If at most 20 are new they are read blind, mixed with as many already read, whose answers are hidden, by the rubric of that reading: useful (true, the fix works, a maintainer would take it for realistic data), taste (true, not worth it), wrong. The reader is not the one of that reading: how it agrees on the alerts already read is given.

**Outcome**, 27 December 2026, v4.0.0 as published (`results/chances-and-proofs.json`, `results/slow.json`).

- **Chances**: the 580 pairs voted on are all told with the same chance. So is every other answer of that reading, 1,973 alerts at 80 steps and 2,556 answers of `find`. 21 alerts are new at 80 steps, all in the one repository whose `check` had given no answer. The table of groups stands as it is.
- **`sci slow`**: 12 alerts on the 42 projects. 9 of the 18 are still told, with the 4 useful ones, 5 of taste and none of the 4 wrong ones. 3 are new, all in one test, read as taste: 4 useful of 12. The filter was chosen after the first reading and on these alerts: this is not a rate for other code.
- `sci slow --all` tells 714, among them 30 of the 40 and the 5 useful ones; about 680 were never read, and were not.
- The new alerts were to be read among others already read. The reader had seen those verdicts while checking that the places were the same, so the three were read alone and no agreement is given.

## Fifth run: Codex, with the published program

Written on 27 December 2026, before its first trial. The fourth run used an earlier build, and its replay on the published program leaves 30 of 77 trials unsettled: its counts cannot be given for v4.0.0. This run measures the published program.

- **Tasks**: the 31 hard sealed tasks of the fourth run (`hard.jsonl` in `sealed.sha256`), the same prompt. They are not new: the makers have seen counts on them, never the tasks. Nothing was changed in the product since.
- **Agent**: Codex CLI 0.177.4 on a ChatGPT plan, `gpt-6.1-terra`, effort `medium`, in both arms: the model and the effort that the owner of this machine uses. One configuration for both arms, `codex.toml`. One trial per task and arm: 62.
- **Arms**: `none`; `installed`, exactly what `sci init codex` of the published v4.0.0 (SHA-256 beginning 9e7a4783a616) leaves: the tools, the hooks, the text in `AGENTS.md`. The project and these two hooks are trusted in the agent's configuration, in both arms, as a user does on opening the project. The index is made before the agent starts; its time is inside the seconds and also given apart.
- **Isolation**: the sandbox of the other runs, a home and a `CODEX_HOME` of its own for each trial. Codex alone reaches the hosts of its model, through a proxy that opens nothing else; its commands run in its own sandbox, without network, and can read neither the login nor the proxy. Web search, plugins, applications and browser are off. The login is bound, not copied; each text is searched for its tokens before it is kept.
- **Main figure**: trials that reused in `installed` minus in `none`, paired by task, 95 % range by resampling the tasks. Both counts are given. Same rule of reuse as before (`judge.py`). With 31 pairs only a large difference can be told from chance: a range that holds 0 is reported as "no difference shown", whatever the sign.
- **Beside it**: trials where the list given with the request holds the function to reuse (same file, same last name); time and tokens per arm (means, and medians for the time); trials cut by the clock (2,400 seconds), which count as they stand, no reuse if nothing was written; how often the agent asked `sci` itself.
- **Reading**: every trial that the resolver does not count as reuse is read by the judge without the arm (`reading.py`, identical codes once): written again, omitted, or an equivalent function called, which counts as reuse. The count without this reading is given too.
- **Order**: tasks in a drawn order; the two arms of a task one after the other, which first is drawn. Two tasks side by side at most.
- **Run again, counted apart**: a trial that ended by an error of the client, of the server or of the plan's quota, or where the hook was not called at the request, or where the tools or the text did not reach the model. Never for what the agent did. Four failures in a row on one trial stop the run.
- **Stop**: all trials done, or half of the plan's week used. When the window of five hours is full the run waits for its reset. If it stops early only tasks finished in both arms are counted.
- **Pilot**, not counted: two public tasks, both arms (one of them once more for the plumbing). In `installed` the list, the tools and the text stood in the messages the model received before its first answer, the hook was called at the request and at the write, and the agent called the tools before and after writing. No outcome of the pilot changed a rule.

**Outcome**, 27 December 2026, v4.0.0 as published (`results/agents-5.json`). 62 trials, none cut by the clock, none run again.

- **Reuse**: 30 of 31 with `sci`, 28 of 31 without, +6 points (0 to +16). The range touches 0: no difference shown. Two tasks were won, none lost, 28 reused in both arms and one in neither. Without the reading, 27 against 25, the same difference.
- **Reading**: 8 codes for the 10 trials that the resolver does not count, read without the arm. 6 trials call an equivalent function (3 in each arm), 4 write the thing again (3 without, 1 with).
- **The list given with the request** was said in 29 trials of 31 and holds the function to reuse in 2; both had reused without it too.
- **Cost**: 35.0 seconds on average against 27.7, +7.3 (+5.2 to +9.4), 1.1 of them for the index; medians 31.0 and 25.7. Input tokens 119,724 against 96,467, +24 %, most of them cached; output tokens 1,004 against 847, +19 %.
- **Codex asked `sci` itself** in all 31 trials, before writing, and ran `check_diff` after. No call of the hook failed. The hook refused a write in 4 trials, never showing the function of the task; whether these refusals were right was not read.
- Counted after seeing the results: the answers to the agent's own questions hold the function to reuse in 5 trials, and in 2 others show the code of a function that calls it. One of the two tasks won is among these 2; in the other nothing that `sci` said named the function, so that one may be chance.
- Again the tasks left little room: without help Codex reused in 90 % of them.
- The run took 28 % of a window of five hours at its end, pilot included, and 5 % of the week.
