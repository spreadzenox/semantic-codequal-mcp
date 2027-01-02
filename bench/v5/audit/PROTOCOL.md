# An agent with the list and the same agent alone, at equal tokens

Written before any run. The question: does an agent that starts from the list of `sci audit` find twice as many true problems as the
same agent alone, for the same tokens?

## Who, where

- **Repositories**: ten of the open corpus (`bench/v5/corpus.json`), drawn by `arms.py draw` with seed 9: at most one a language as
  long as languages last, 5 000 to 60 000 lines, none used to tune `sci audit`. A repository for which the list is empty stays in.
- **Agents**: two of different families, the same model and settings in both arms. One run for each agent, arm and repository: 40 runs.
  The order of the runs is drawn too, so that a slow hour does not fall on one arm.
- **Copies**: each run has a clean copy without `.git`. No network, no other tool called sci, nothing run from the project.

## The two arms

The same prompt (`arms.py prompts`). It asks for problems a maintainer would accept to correct: repeated code, rules or data, slow
work, unused code; each with its places, its cause and its correction. The arm **list** has one more paragraph: the answer of
`sci audit --json` as an agent gets it, a warning that it may be wrong, the order to check each entry in the code and to report only
what holds, then to go on beyond it. Both arms know their budget.

An entry of the list copied without being true counts against the arm like any other false finding.

## The budget and how it is held

**300 000 tokens**: what the model reads for the first time and what it writes, thinking included. What is read again from the cache is
reported apart, not counted. The list is read, so it is paid.

An agent does not hold a budget by itself. So each finding is written with `note.py` as soon as it is checked, which adds the hour; the
log of the session gives the tokens spent at each hour; `count.py cut` keeps the findings written before the budget was reached. An
agent that stops before 80 % of the budget is sent on once (« continue with the folders you have not read »); what it has at its second
stop is its answer, and what it spent is reported. The same cut at 100 000 and 200 000 gives the curve.

## Who judges, and what counts

1. **One pile**. `count.py pool` mixes the findings of all runs of a repository, without arm nor agent, worded in one form, in a drawn
   order. The key is kept apart.
2. **Two judges of two families**, none being an agent of the runs when it can be avoided, may open the repository. For each finding:
   `true` (the places and the cause hold, and a maintainer would accept the change), `minor`, `wrong`. A finding is true when both say so.
3. **The same problem once**. Two findings whose places meet are shown to the judges as a pair: is it the same *cause*, cured by the same
   change? The same lines are not enough: a function can be slow and copied. They are one problem only if both judges say yes. A run
   that tells one problem three times found one.
4. **Luck**. For each run, `count.py pool` also makes as many answers as it gave, of the same kinds and sizes, at places drawn at random
   in the files of the repository. (a) `count.py score` says how many of them meet a true problem of the same kind by their lines alone,
   200 draws a run: what an arm finds is given beside that number, and minus it. (b) One in ten items given to the judges is such an
   answer, with the words of a real one: more than 1 in 10 of these called true and the judges are too easy, the whole is judged again
   by others.

## What is measured, and the thresholds

For each repository, and an agent: distinct true problems found in the budget, with the list and alone.

- **Main**: the ratio of the sums, list / alone, all runs together. **Reached** at 2.0 or more, with the low end of the 95 % interval at 1.5
  or more. Interval: repositories drawn again 10 000 times, both agents of a repository kept together.
- **With conditions**: each agent alone at 1.5 or more; the share of true findings with the list not under the share alone by more than 5
  points; both arms above luck.
- **Not proven** when the interval holds 1. **A gain, not the goal** in between.
- Also told, without threshold: the ratio without what the list itself says (does it lead elsewhere?), by kind, and at the two smaller
  budgets.

The list holds copied code only as long as the other sources are off (`audit/sources.rs`), while the agents look for four kinds: the runs
wait until slow and unused code are in it, or the answer is known for repeated code alone.

A trial run on one repository outside the ten checks the scripts; it is not counted. Nothing in `sci audit` changes between the first
counted run and the last. If a run breaks (no log, no answer, no quota), both arms of that agent on that repository are run again.
