# Real tasks: does an agent use what the repository already has?

Nothing here is generated: every request comes from the history of a repository that agents wrote, at the commit where one of
them wrote again a function that was there. No script here starts an agent. Python packages: `bench/v5/requirements.txt`, and
the reader `bench/v5/past` (its parent folder in `SCI_PAST` when it stands elsewhere). `python test_tasks.py` tries everything
on a made-up repository, offline.

| file | what it does |
|---|---|
| `mine.py` | the functions of a history that were born as copies of others |
| `build.py` | chosen commits → tasks: parent commit, request, what existed, what was written, why reuse was right |
| `grade.py` | a change → `reuse`, `copy`, `doubt` or `other`, without sci and without a model |
| `check.py` | the repository's tests, offline in `bench/v4/sandbox.sh`, before and after the change |
| `suites/` | which suites of the public repositories run without a network, in containers, at the parent commits |
| `runs.py` | single tasks: plan, prepare, read back, report |
| `sequence.py` | fifty real requests in a row, from one commit |
| `chain.py` | the same runner for a sequence: one folder, one session for each request |
| `count.py` | what a sequence left: functions written twice, slow places |
| `shorten.py` | replays recorded searches with a shortened output (no agent) |

`chosen.json` holds the choices made by hand for the public repositories, `sequences.json` the starts and commits of the public
sequences: `build.py` and `sequence.py make` turn them into tasks and requests again from clones. A part of the bench (16 tasks, one
sequence) comes from a repository that is not public and is not here.

## Single tasks

**A task** is kept when the function that existed is not trivial, when calling or extending it was the right choice (written in
`why`), and when the real commit message, pull request or issue is enough to act on. The request never names the function nor
its file. `words` says `original` or `edited`: edited means shortened, joined, or cleaned of what gave the answer; no fact is
added. A task whose text would have to be completed is dropped.

**Before the scored runs, a screening.** A gain is asked on tasks where an agent alone fails at least 40 % of the time. Which
tasks those are must be read on runs of their own (`--arms none`, another `--out`), never on the scored ones: choosing on the
scored runs would make the arm without sci look worse than it is, by chance alone. Fix the list, then plan the scored runs.

**A run**: `runs.py next` lays the parent commit in a folder with one commit and no history, installs sci as `sci init <agent>`
does in the arm `installed`, writes `prompt.txt`, and prints one line. Start the agent in that folder with that text and nothing
else, then `runs.py done <run>`. The two arms of a pair follow each other in the plan, in a drawn order: run them close in time.
Stop when you like; `next` starts again from what was given and not answered. `void <run> <why>` for a client that fell or a
quota that ended: the run is prepared anew and the report counts it.

What the person who starts the agents must see to:

- `sci` of the version under test on the `PATH` of the arm `installed`: the files that `init` writes call it by name. Best on
  the `PATH` of both arms, since the arm without is not told of it.
- Codex and Antigravity run the hooks and servers of a project only once it is trusted. A run of the arm `installed` with no
  sign of sci in the log says nothing about sci: `sci_calls` is in every row, look at the first ones.
- `--work` under a path that tells nothing: not `…/sci/bench/…`. The folder's own name is that of the repository.
- The same settings, model and effort in both arms, no personal rules or memory of the user in either.
- The network: the answer is on GitHub. The prompt forbids to look outside; `elsewhere` lists what looks like it, and those runs
  should be read, then voided when true.
- Logs: Claude Code, Codex and OpenCode are read from their own folders (`AGENT_HOME` to change it). Antigravity needs
  `--log` with the output of its `stream-json` format.

**What is counted**: reuse; tests broken by the change where the repository has a recipe; input, cached and output tokens, seconds
between the first and the last line of the log, tool calls. A `doubt` or `other` goes to a reader who is told neither the arm nor
the agent (`runs.py questions`). The report gives differences by pairs with 95 % intervals drawn by repository, because tasks of
one repository resemble each other.

A run is compared with its parent commit, never with the tests of the real commit: those import by name what the real commit wrote,
and a change that reuses instead would look broken. A change holds the answer of its task: do not send it to a public runner.

**The grader's errors**, on 54 tasks of 17 repositories (9 languages): 54 of 54 real commits said `copy`, an easy test since the
same closeness chose them; 53 of 54 reuse solutions written by hand said `reuse`, one `doubt`. On 222 later commits of the same
repositories that had nothing to do with the tasks, 13 sure verdicts, read one by one, none wrong. The solutions were
written by the author of the grader, who corrected it on them: agents will find forms that neither foresaw. Read a sample of
sure verdicts of each arm, at least 30.

## Fifty requests in a row

`sequence.py make` takes the first-parent commits after a start, in order, and keeps those that change sources and say what they
want; its head says what it leaves out. Left out too: requests to remove duplicated code, which would do the measured work.
Starts were chosen where the history wrote things twice, so the counts say what sci does where there is something to do, not how
common it is. A later request may rest on what the real history did meanwhile; the agent does what it can with its own code, and
both arms meet the same text.

`chain.py next` gives the next request of every waiting run, always in the run's folder; after `done` the folder is committed as
it is. One agent and one arm hold one folder, so a run cannot be cut in parallel, but runs can.

**The count** (`count.py`) has three kinds of lists: the reader of `past`, sci's own `duplicates` and `slow`, and blind readers.

1. `lists` prepares, for each run that is over, a copy of its end without the files that connect sci, and `prompt.txt`.
2. At least two readers of different makers, neither the agent of the run, answer in that folder; `found` takes their lists in.
3. `questions` pools everything named, without its origin, in the order of a hash; three judges answer; most votes decide.
4. `report` gives the confirmed count of each run, how much of it each list had found, and the lines written: an agent that
   does less also repeats less, so read the count for each new line beside the count.

What no list finds stays unknown. When readers confirm much that neither `tree` nor `sci` found, the two readers' overlap says how
much is still missing. Slow places rest on the readers almost alone.
