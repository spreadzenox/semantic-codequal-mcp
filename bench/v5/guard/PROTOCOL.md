# What the guard says at real commits, and how often it is wrong

Written before the guard has been run on any commit counted here. The question: placed before each commit of a repository
that agents write, does `sci guard` stop them wrongly at most **once in ten commits**, and is what it says worth stopping for?

## Which repositories

- From the 333 public repositories with 300 to 3 000 commits, most of the last ones signed by a coding agent, that the team of the
  histories listed on 28 December 2026. Left out: every repository already named in any list used to build or to tune any part of
  sci v5, and every one that could be in the sealed bench by the terms of its search (some stars, created before 15 October 2026).
- Taken in the order of `sha256("guard" + name)`, three at most for a main language, until there are **20**. A repository that no
  longer exists, or has fewer than 20 commits that count, is replaced by the next in that order, and it is said.

## Which commits

- One parent, and at least one file added or changed in a language that sci reads. A commit that touches only texts or images can
  bring no alert: counting it would only make the rate look better. Mechanical ones (robots that update dependencies) are left out too.
- **20 for each repository, 400 in all**, in the order of `sha256("guard" + commit)`, those signed by an agent before the others.
- **All of them count**: silent ones, those on which sci fails (a failure is told apart, never taken for silence that is right), first
  commits of a new folder.
- Each is played as it was made: the files of the commit are staged on top of its parent, the index of sci is warm from the parent, and
  `sci guard --json` answers with its ordinary settings. Nothing of the repository is run.

## What an alert is, and a false one

- An **alert** is one entry of `stop`. A commit with three entries has three alerts.
- Two readers of two families, neither of which built sci, read each alert alone, with the code it names and the lines the commit
  adds, not its chance. Each says one of:
  - `stop`: true, brought by this commit, and a careful maintainer would rather have it changed before it is merged;
  - `minor`: true, but not worth stopping a commit for;
  - `wrong`: not so, or it was already there before this commit, or the two should stay apart.
- An alert is **false unless both readers say `stop`**. The milder count, false only when neither says `stop`, is given beside it and
  decides nothing. An alert that a reader leaves without answer counts as false.

## Two levels, on the same commits

Added on 28 December 2026 at 16:40 UTC, before any answer of the guard at these commits was read. A first run had been started on a
program without the rule for warnings that v5 took the same day; it was given up and its output, encrypted, was never
fetched nor read (corrected afterwards: this said that it was stopped; it had run to its end).

- **Ordinary**: `sci guard`. For functions, the warning rule of v5: sharing would save 40 tokens at least.
- **Strict**: `sci guard --strict`. Only when, besides, sci can write the call that replaces the new function. Nothing about parts of functions.

Each has its own figures and its own verdict by the four points below; readers do not know which level an alert comes from. False alerts are
counted for each **commit played**, not for each alert: that is what the goal asks. The strict level speaks seldom: under 10 alerts, its
share of right ones is given as a count and settles nothing. The number of alerts that both readers want and that only the ordinary
level gives is the price of the strict one.

## What decides

1. **False alerts ≤ 1 for 10 commits**: their number over 400. The upper end of its 95 % interval, drawn again by repository, is given;
   when it is over 1 for 10 the goal is said to be reached on this sample only. The ambition is 1 for 25.
2. **Worth stopping for**: at least 60 % of the alerts are `stop` for both readers and 80 % for one at least, the bar of every source of
   `sci audit`. Without this a guard that never speaks would pass.
3. Told beside them, without a bar: alerts right for both in 100 commits, commits stopped in 100, the largest number of false alerts of
   one repository, results by kind of alert and by language.
4. **Time**: the median and the slowest of the 400 on a free runner, by number of files; and under 2 s on a repository of 2 000 files
   once warm.

If one of the first two fails, the guard is not announced as reached. What is learnt from these answers may change the rule, but then
only new repositories, the next in the order above, can confirm it.

## What is frozen

The program is the commit named in `RESULTS.md`, built before the first of these repositories is cloned. The rule was set on
the ten histories of `histories.json` and on repositories of the training corpus, which are not in the 20. Sources that `sci audit` does not
state yet (rules, slow code, unused code) are off by the same word in `sources.rs`; the guard says nothing of them. Files copied whole
are not told either: of 40 such alerts read before this protocol by one reader, none was useful.
