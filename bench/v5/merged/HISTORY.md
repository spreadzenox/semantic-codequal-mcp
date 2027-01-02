# Does the history of the files say which copies to show first

Written 31 December 2026, after the result of RULE.md (an order learnt on the code alone gains nothing among whole functions) and before any history was read for this question.
No model is called, no reader asked.

**The question.** Authors merge what they come across. Does the machine's git history (are the copies alive, do their files change together, or one without the other) put the families that authors
merged earlier in the list, and is what it lifts more useful, or only being worked on?

## What is read

At the parent commit, by one command of git: names and states (added, changed, gone) of the files of the last commits, 1,000 at most and none older than 12 months **before that commit**; merges left out, renames not followed, no content.
A commit of more than 100 files counts for nobody. For an entry of the list, over the files of its places:
days since the last change (the newest and the oldest of them); commits that touch two of its files or more; commits that touch one only, in all and since the last common one; the share of the first; made by the same commit or not, when the making is
in what is read; age of the youngest; commits of the most and of the least changed. Beside: days and commits read, and whether all places are in one file.
"Changed one without the other after they were equal" is only approached (one touched alone since the last common commit): the names do not say if they were equal, nor which function changed.

**Time.** Measured on the repositories of 10,000 commits and more, on a runner: 9 in 10 must be read within **300 ms**. If 1,000 commits do not fit, 300 are read, chosen on time alone before any share is counted. If those do not fit: the end.
Measured (before any share): 5,221 commits; of the 119 in 57 repositories of 10,000 commits and more, 1,000 commits are read in 59 ms (median), 108 ms (9 in 10), 185 ms (99 in 100). 1,000 are kept. The command came just after one of 300, so the disk
was warm, and the clones were freshly packed.

## 2. The order

The learning side and the folds of RULE.md, the same families, each repository weighing the same. **Whole functions only, kind against kind**: the places that hold a kind keep holding it, only entries of the same kind change places.
Beside it, told and not decisive: free among whole functions.
Numbers: history alone; history and the chance; code and history; and code alone, to know what comes from the history. Two learners (lambdarank 8x200 and 4x60).
**Early stop: the best setting with history gains under 3 points in the first 20 over today's order**, kind against kind. With 6 settings tried, the best is a little flattered.

## 3. Useful, or only being worked on

On the families already judged (those of `judged.py`), at the commit that was judged. One signal: the score of the learner taught on the commits with the history alone (lambdarank 4x60). Inside each kind, families are cut in four bands of chance; inside each band, in two halves by the signal.
Share of useful in the upper halves and in the lower halves, all bands together; interval by repository.
**The upper half must be better by 5 points or more**, blind and open votes together. Otherwise history does not enter the order. Beside: the same for each number of the history alone, told and not decisive.

## 4. The closed part

Opened once, only if 2 and 3 both hold: **+10 points in the first 20** among whole functions, kind against kind, and not more than 1 point of useful lost in the first 10 and 20 of the judged lists.

# Result, 31 December 2026

5,064 commits of 1,767 repositories (4 commits without a history). **2 holds, 3 does not: history does not enter the order. The closed third stays closed.**

**The order.** Whole functions only, entries of the same kind change places, first 20, each repository the same:

| numbers | first 10 | first 20 | first 50 | against today, first 20 |
|---|---|---|---|---|
| today's order | 28.3 | 37.4 | 50.5 | |
| code alone (4x60 / 8x200) | 28.9 / 29.4 | 37.9 / 38.0 | 51.1 / 51.2 | +0.5 / +0.6 |
| history alone | 26.9 / 26.5 | 34.9 / 34.8 | 48.7 / 48.0 | -2.6 / -2.6 |
| history and the chance | 34.9 / 34.7 | 44.5 / 44.3 | 57.2 / 56.8 | +7.1 / +6.8 |
| code and history | 35.3 / 35.3 | 44.6 / **45.0** | 57.6 / 57.5 | +7.1 / **+7.6** (6.5 to 8.8) |

The gain comes from the history, and nearly all of it from two numbers: days since a file of the family last changed, and age of the youngest file. A merged family was changed less recently than only 29 in 100 of the others of its kind.
Changing together (57), changing one without the other since (53) and being made by the same commit (51) say little: 50 is chance.

**Useful, or being worked on.** 1,269 judged families of 120 repositories, inside a kind and a band of chance, share of useful:

| signal of the history | upper half | lower half | difference |
|---|---|---|---|
| all (**bar +5**) | 36.8 % of 622 | 36.3 % of 622 | **+0.5** (-7.8 to +8.7) |
| read blind by two judges | 73.6 % of 148 | 75.7 % of 148 | -2.0 (-15.0 to +11.1) |
| votes of an open model | 23.2 % of 465 | 24.5 % of 465 | -1.3 (-6.5 to +4.3) |

The days since the last change alone: +0.2. Of ten numbers looked at one by one, two pass 5 (commits touching both files +5.9, commits of the most changed file +5.5); both intervals hold zero, and they are the best of ten.
The interval is wide: a small gain is not excluded. The judged repositories have the same spread of days since the last change as the mined ones (median 23 and 11 days, a quarter over 4 months), so this is not for want of difference.

So the history says **what somebody is working on, not what is worth merging**. The lists of the mined commits were deleted after this count; miner, reader and scripts make them again.
