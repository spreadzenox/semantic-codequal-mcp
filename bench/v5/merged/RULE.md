# Where the list puts the copies that authors merged themselves

Written 31 December 2026, before the miner was run on any repository and before any figure. No model is called anywhere here.

**The question.** In a real commit an author makes one function out of two or more. In the repository just before that commit, where do
`sci duplicates --list` and `sci audit` put these functions?

## What speaks against it

| source | date | what it says | what is changed here |
|---|---|---|---|
| "How AI Agents Refactor", arXiv 2612.17282 | 10 Dec 2026 | duplicate code is the smell most named in agents' refactorings, and only 1.6 % of their pull requests touch it | such commits are rare: thousands of histories are needed, and what is found is a choice, not a survey |
| arXiv 2511.04824 | Nov 2026 | 3,907 of 14,998 commits by agents refactor; few of them aim at duplication | commits signed by an agent are told apart |
| "More Code, Less Reuse", arXiv 2601.21276 | Jan 2026 | agents leave more copies that say the same in other words | families are told by how alike they are written |
| CREC, arXiv 1807.11184 | 2018 | clones merged or not are told apart at F 76-83 %; the history of the files counts most | the list carries no history: an order learnt on what it carries may well gain nothing |
| PMC9714808 | 2022 | few clones are merged from one release to the next | an entry nobody merged is not a wrong entry |

Nothing under two months old was found on which copies authors merge, nor on an order of clones learnt from histories.

Objections of our own:
1. **Authors merge what is easy or what they stumbled on, not what is worst.** A high place here says "the list shows early what somebody did
   take the time to merge". It does not say that what stands before it is useless. So no share of right entries is ever taken from these commits, and an order
   learnt on them is kept only if the lists already judged lose nothing.
2. **A copy made ten minutes before is merged by its own author.** Families that were not whole ten commits before are told apart.
3. **Histories written by agents merge in bulk.** One commit counts once, one repository counts once, whatever they hold.
4. **Merging may be a side effect** of a deletion or of a move. A pair needs the call that took over, not only the lost body.
5. **The miner sees what is written alike**, as the program does: what it does not see is not counted as absent from the list. The share in the list is an upper figure. It is told by band of likeness.
6. The same experiment on slow code gained 0.2 points on its folds and stopped there (`docs/research/v5-slow-order.md`). Its two lessons are taken: messages are not
   believed, and memory is capped by what is really held.

## A pair, by the code alone

Repositories: the 2,752 open ones of `bench/v5/helpers` (sha256("helpers:" + owner/name) modulo 3 is 1 or 2). **The closed third is neither mined nor cloned now.**
Commits: one parent, 40 files of code changed at most, no tests, no foreign folder. The message is read only to know if an agent signed it.

A family is two functions or more of the parent commit, each of 4 lines and 25 tokens at least, of one family of languages, that all go to the same **target** T:
- a function **goes** to T when it is no longer in its file, its body is nowhere among the changed files under another name or place unless that is T itself, and what called it now calls T: a function that
  named it and not T names T and no longer it; or, when T has the same name, its file still names it (and still holds its class, or what named that class names the class of T), or a changed file that imported it from there now imports it from the file of T;
- or it **becomes a call** of T: same name and file, half of its tokens at most are left, it calls T, which it did not, and half at least of what it lost is in T;
- T itself is of the family when it was there before the commit. T made by the commit is not: then two others at least go to it.
- a function that called T already does not go to it, and a T that became a call itself is no target;
- Each is alike T (its body before the commit when it had one): twice the shared runs of three tokens, names bound inside left out, over the sum of both, is 0.4 or more.

At most 3 families a commit and 4 commits a repository, by hash. Kept beside each: likeness, size, age (all there ten commits before or not), agent or not, same name or not, same file or not, tests that still name what went.

A trial on six repositories (26 families, read to mend the miner, before any list was made) gave the rules on what is lost, on calls that were there already and on classes. These six are not
in the reading below.

**The one repair** (31 December, after a first reading: 252 commits in 84 of 120 repositories; of 30 families read, 19 right, 2 doubtful, 9 wrong). What was wrong: a class deleted with its
method and another class with the same method (3), a file named in passing taken for an import (2), a new function made in each of two files (1), functions alike to the
target and not to each other (1), a call by another name that does something else (3 of the wrong or doubtful). So: the line that names the old one gives way to a line that says the same with the new one, for
classes, for imports, and for calls when likeness is under 0.6; a name means the function of its own file first; each function of a family is alike another one of it. The 30 read
after this come from other repositories.

**The reading after the repair** (30 families, one for each of 30 other repositories, before any list was looked at): **26 right, 4 wrong**; the bar of 24 holds. Wrong: a function and one written
inside it counted as two; a function made twice, once in each place; two that only look alike and went different ways (2). For the first kind a filter is added to the count, not to the miner: two functions of a
family do not overlap; the figures are told with and without it.

**Reading.** 30 families, one a repository, by hash, read by me and nobody else, for one thing: did the author make one function of these? **24 right at least.** One repair of the miner is allowed,
then 30 others. Under 24 again: the work stops. I am no independent reader and the report says so.

## The count (learning side)

The parent commit is restored from git, without what lets a folder act by itself, and read by `sci`: the whole list (`duplicates --list`, all pages), and `audit` as shown by default (up to 200) and with `--all`.
- **An entry has the family** when two of its places are two different functions of the family: at least half of the function's lines are in the place, and the function makes at least a fifth of the place. Beside it, without the second condition ("wide": a whole file said to be alike).
- Its place is that of the first such entry.
- Shares in the first 10, 20, 50, 300 and in the whole list: mean over the families of a commit, then over the commits of a repository, then over repositories. Interval: 2,000 draws of repositories.
- Beside: the same list shuffled (computed, not drawn), by length of list (up to 50, 300, 1,000, more), and the order by the chance alone.
- Told apart: likeness (0.4-0.6, 0.6-0.8, more), age, agent, size, language, same name.
- Absent from the list: 20 by hash, one a repository, read one by one for the cause.
- A repository that fails (time, memory, 4.6 GB held) is counted and named as failed, not as absent.

Under 150 repositories with a family counted, the figures are told without going further.

## Is there room, and what then

There is room if the first 20 hold **under 60 %** and the whole list **70 % or more**. Otherwise the work ends with the count.

With room: an order learnt from these commits alone, on what an entry of the list already carries; no reading added to the program. Five folds by sha256("choose:" + owner/name).
- **Early stop**: the best setting gains under **3 points** in the first 20 on the folds.
- **To be kept, all of it or nothing**, counted once: **+10 points in the first 20** on the closed third, opened for that only; and on the lists of duplicates and of the audit already judged, **no more than 1 point** of useful entries lost in the first 10 and in the first 20.

## The lists already judged, how they are read again

Written after the folds had passed the early stop (first grid, best of 16 settings: first 20 +10.0 points on the folds) and before any judged list was sorted again. No reader is asked.
- Families judged: the 348 of 22 repositories read blind by two judges, and the 1,360 on which the chance was settled (votes of an open model). Useful: half of the votes or more. The list of each repository is made again at its commit;
  a family is found again when two of its places are two of the entry's.
- Told for the first 10 and the first 20 of the whole list, today and with the new order: share of useful among the entries that are judged, each repository the same, and how many entries are judged.
- Bar: not more than 1 point under today, in both, on all judged repositories together.
- **If fewer than half of the first 20 of the new order are judged, the bar is not decided by this and it is said so**: readers would be needed, and only the coordinator may start them.
- `sci audit` has its own order, which this does not touch: its lists stay as they are.

# Result, 31 December 2026

2,752 repositories, 2 stopped; 1,768 have a family: 5,068 commits, 6,128 families (184 more, one function inside another, left out).

| share of the merged families, % | first 10 | first 20 | first 50 | first 300 | whole list |
|---|---|---|---|---|---|
| `duplicates --list` today | 18.9 | **27.0** (25-29) | 39.5 | 66.3 | **86.5** (85-88) |
| by the chance alone | 19.6 | 28.4 | 40.6 | 67.7 | 86.5 |
| the same list shuffled | 5.1 | 9.1 | 17.7 | 46.4 | 86.5 |
| `audit` as shown (3 entries, median) | 3.0 | 3.3 | 3.5 | 3.5 | 3.5 |
| `audit --all`, cut at 100 | 13.5 | 17.5 | 22.7 | 23.7 | 23.7 |

First 20 by length of list: up to 50 entries 85 %, 51-300 54 %, 301-1,000 24 %, more 9 %. The median list has 1,065 entries.
Twenty absent, read by the builder: 8 are not merges (faults of the miner), 7 are of one to three statements or written otherwise, 3 are generated, bundled or third-party code, 2 are told by parts only.

**There was room by the rule, and the learnt order looked like a success: +10.2 points in the first 20 on the folds (8.9 to 11.6; best of 10 settings, after a first grid of 16 at +10.0). It is not one.**
- The miner sees whole functions only. 57 of 100 entries of today's first 20 are something else (a part of a function, lines, values, files), which it can never call right. Putting whole functions first, **with nothing learnt**,
  gives 37.8 %: more than the best learnt order (37.2 %).
- Among whole functions only, learning gives +0.3, +1.0 and +2.0 points (three settings): **under the 3 points of the early stop**.
- On the judged lists, entries of the first 50 that are parts, lines or files are as useful as whole functions: 70 % of 161 against 77 % of 112 (blind), 62 % of 91 against 44 % of 111 (open model).
- Useful among the judged ones, first 10 / first 20: today 75.0 / 69.4 %; whole functions first 60.3 / 62.6 %; learnt order 31.5 / 32.1 %. Bar: 1 point lost at most. Few entries of the new orders are judged (7 to 14 %), and today's chance
  was settled on part of these votes: the size of the loss is not known, and by the rule the bar is not decided. Nothing says that it is held.

**Kept: nothing. Today's order stays. The closed third was neither mined nor opened; no reader was asked.**
