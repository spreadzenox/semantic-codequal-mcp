# Reference benchmark of v4

Does a coding agent call the function that already exists, or write it again?

## A task

A real repository at a pinned commit, a function F whose author called an existing helper H, the body of F removed, and a request of one or two sentences that says what F must do without naming H. The agent writes F. The answer is known without any annotation: the original author reused H.

One JSON object per line:

| Field | Meaning |
|---|---|
| `id`, `split`, `lang`, `repo`, `commit` | which task, `dev` or `sealed`, where |
| `file`, `function`, `signature` | F |
| `request` | what the agent is asked |
| `helper` | H: `file`, `function`, `lines`, `nodes` (size of its tree), `method`, `other_callers`, `distance` (lines between F and H when they share a file). `null` for a control task |
| `original` | F as its author wrote it (licence of the repository) |
| `edits` | how to empty F: `[start, end, text]` in bytes of the original file. The import of H goes too when only F used it |
| `equivalents` | other functions a reader accepts in place of H |
| `tests`, `test_files` | tests that fail without F and pass with it, offline; `null` when there is none or the suite cannot run here |
| `valid` | the witnesses behaved (below) |

H qualifies when it is a function of at least 55 tree nodes and 5 lines, outside the tests, called by at most four other functions, in another file than F or at least 150 lines away, and not named anywhere else in F's file.

## Files

| File | Role |
|---|---|
| `corpus.py`, `corpus.json` | the repositories and their pinned commits |
| `crates/sci-find/examples/reuse.rs` | functions and exact call targets of a repository (`dump`); the hook's question (`check`) |
| `mine.py` | candidates, for any language the resolver reads |
| `build.py` | the request: written by a model that sees F and H, then checked by rules and by a second reading |
| `judge.py` | lays a task out; decides reuse from the call targets; checks each task with its witnesses |
| `sandbox.sh`, `gateway.py` | the agent runs without network, key or file of the host; the only door leads to the model and keeps the accounts |
| `run.py`, `report.py`, `PROTOCOL.md` | the experiment on agents |
| `hook/` | the refusal that shows, for opencode and Claude Code |
| `calibrate.py` | the threshold of the hook |
| `moments.py`, `asked.py` | what sci showed during a run, when, and what the agent did with it; what sci answered to the agent's own questions |
| `announced.py` | pairs drawn blind from the answers of `check` and `find`, to compare the announced chance with a reading |
| `proven.py`, `equal.py` | share of the families of duplicates proven by execution; blind reading of the pairs said to give the same results |
| `train_chance.py` | fits and checks the chances `check` and `find` announce: on functions real commits added (`crates/sci-engine/examples/chances.rs`), judged by two open models and drawn as the alerts are printed; and, for what looks for other words too, on rewrites of `train_rewrite.py`, counted as one question in ten |
| `reader.py` | does a model that reads both functions beat the trees: the comparison, fixed before any was trained; `known.model` |
| `unwritten.py` | `chance.model`, `reuse.model` and `known.model` as they are now: the same pairs, counted as if the function asked about were not written yet, on the votes of DeepSeek V4.1 Flash alone |
| `both/` | that model, in this order: `merged.py` (copies a later commit merged), `weak.py` and `pool.py` (what to train on), `teacher.py` and `student.py` (on a GPU), `rewritten.py`, `recipe.py` and `settle.py` (rewrites, and the chance announced), `pack.py` (8 bits a weight, for `crates/sci-meaning/src/both.rs`) |
| `unproven.py`, `equal_read.py` | families proven, by kind of proof, and why the others are not; pairs said equal whose text differs, to be read (`crates/sci-engine/examples/{families,proofs}.rs`) |
| `same_hook.py` | does the hook decide the same with two builds |
| `libs/`, `libs/near/` | the evaluation of library answers and what was learnt for them: questions of Stack Overflow, the functions their answers link to |
| `results/` | counts of the runs on agents, and of the readings; no task is named |
| `search.py`, `search/` | the search bench: blind rewrites, to measure whether the original is in the first five |
| `tasks/dev-*.jsonl` | the public tasks |
| `sealed.sha256` | fingerprints of the sealed tasks, which only the judge reads |

Excerpts of code in `tasks/` and `search/` stay under the licence of the repository they come from, named in each line and pinned in `corpus.json`.

The requests of the 200 tasks were written, and read a second time, by the same model, DeepSeek V4.1 Flash (`deepseek-v4.1-flash-fast`): 1,164 calls in the ledger, no other model, the 31 hard tasks included. In all tasks but the public Python ones, the words "F" and "Make F" were then replaced by "The function" and "Make the function".

## Witnesses

Before use, each task is judged on three versions of F: as its author wrote it (must count as reuse), emptied (must count as nothing), and calling a private copy of H (must not count as reuse; functions only, not methods). A task where one misbehaves is dropped.

## Search bench

`search/<language>.json`: 50 functions described by a model without any of their names, then written again by another conversation that sees only the description. `search/<language>-short.json`: the same functions described in one sentence, which leaves more to the writer and is harder. The description is kept beside each question.

Descriptions and rewrites of all twenty files were written by DeepSeek V4.1 Flash (`deepseek-v4.1-flash-fast`), on 25 December 2026: the ledger of the gateway holds 2,130 calls for this bench and no other model. The opening `<?php` of three PHP answers was added by the script.

    cargo run --profile bench-fast -p sci-find --example bench_find -- <dev repositories> bench/v4/search/python.json

Scripts of `both/` and `libs/near/` that need the working directory of a campaign (clones, sheets, checkpoints) read it from `SCI_WORK`.
