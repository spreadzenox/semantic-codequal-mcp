# Two figures instead of one, and a second fresh draw: the rule

Written on 31 December 2026, before the draw. The first draw is in [`FRESH.md`](FRESH.md): **not held**, one band of four within 5 points. That verdict stays.

| band of the first draw | told | found | |
|---|---|---|---|
| A: short copies, guard | 57.5 % | 51.5 % | missed |
| B: check, unused code | 72.5 % | 69.6 % | within 5 |
| C: copies of audit, long copies | 79.0 % | 73.9 % | missed |
| D: right to take out | 92.0 % | 86.7 % | missed |

## What sank

Told from the counts alone; no answer was read again.

1. **The draw, first of all.** The 81 % of the long copies came from 152 families of 22 repositories, up to 30 families each: by repository it was known to 72 to 88 % only, not to 5 points. Those repositories had many
   copies, 23 or more for most. The fresh draw takes two at most of each repository, small ones included. Where sci tells fewer than 15 copies of a project, 59 % of the long ones are worth a change; from 15 to 49, 67 %; from 50, 77 %.
   The same order holds for short copies (49, 52, 64), the copies of `audit` (71, 73, 86), unused code (63, 61, 87) and removals (75, 89, 91); not for `check` nor `guard`.
2. **Not the lists.** On the 22 repositories of the first answers, the program told at the draw what it told when they were read: 80 % of 147 long families read as useful, 57 % of 145 short ones, as before.
3. **Not surely the language.** In the fresh draw Go, C++, Rust and C# are 11 to 19 points under. In the first answers, Rust gave 85 % for long copies where the fresh draw gives 43 % to the same reader, and Swift 86 where it gives 46: the language
   does not keep its place from one draw to the other, so nothing is told by language.
4. What cannot be told apart: whether the reader has become more severe. Inside the group of 15 to 49 copies, the same reader gave 77 % then and 58 % now. The second draw has a check for it, below.

## What is told now

Readers answer two questions, and gave them very different answers. Nobody is told one for the other any more.

- **True**: the thing is what sci says it is. Not true: `wrong`, and for `check` `no`, not the same job.
- **Worth it**: a careful maintainer would do it. This is what the single figure was.

| | true | worth it: fewer than 15 copies told of the project | 15 to 49 | 50 and more |
|---|---|---|---|---|
| `duplicates`, 8 statements or more | 99 | 67 | 76 | 76 |
| `duplicates`, fewer | 99 | 49 | 57 | 61 |
| `audit`, copies | 99 | 75 | 75 | 84 |
| `audit`, unused code | 90 | 66 | 66 | 84 |
| `check` | 97 | 70 | 70 | 70 |
| `guard` | 91 | 51 | 51 | 51 |
| `unused`, safe to remove | 89, one question for both | | | |

How they were made, by `share2.py`: all the answers of both draws together, the mean of Codex and Sonnet, Codex being taken in the fresh draw from the table of `FRESH.md`. Inside a kind, each group counts its own answers and 30 more at the share of the kind,
so that a few answers do not make a figure. These are shares measured, told as what they are: no curve, and nothing learns from them. The groups (15 and 50) were chosen on the fresh draw: this is why another one is needed.

## The second draw

**Repositories**: none that the first draw opened. Taken from the unopened ones of `pool4.jsonl`, without those of the hostile users of day 6 and of the two tries of cleaning, and from the first 420 lines that had served the count of unused code
(`pool5.jsonl`), without three whose faults were repaired on sight. Those 420 were seen by that count alone: no item of unused code that it read is taken again. Order: `sha256("chance15b:" + owner/name)`. Named in the draw's log before any is read.
**Items**: at random (seed 25) among all that is told by default with a figure, two at most of a repository for each kind (4 for unused code, 3 for the guard, as before).

| kind | items |
|---|---|
| `duplicates`, long | 150, of which 50 where fewer than 15 copies are told |
| `duplicates`, short | 180, 60 in each group |
| `audit`, copies | 140, 70 under and 70 over 50 copies |
| `audit`, unused | 140, the same |
| `check` | 120 |
| `guard` | 150 |
| removals | 150 |

A group that cannot be filled takes what there is, and it is said.

**Bands**, by the figure told:

| band | what | told |
|---|---|---|
| T1 | true: copies of `duplicates` and `audit`, `check` | 97 to 99 |
| T2 | true: unused code, `guard`, removals | 89 to 91 |
| W1 | worth it: short copies, `guard` | 49 to 61 |
| W2 | worth it: long copies, `check`, `audit` under 50 copies | 66 to 76 |
| W3 | worth it: `audit` from 50 copies on | 84 |

The gap of a band is the mean, over its kinds, of what is found less what was told of each item.

**Bars**: 1. each of the five bands within 5 points: held. 2. A kind more than 10 points off is told as wrong, even if its band is held. 3. Within 3 points everywhere: the next step, told as a finding.
What this can tell: T1 and T2 to 1.5 and 4 points, W1 to 5, W2 to 4.5, W3 to 7: W3 can miss by bad luck alone, one time in six.

**Readers**, as before: Sonnet reads all; Gemini Helium every second sheet; Codex 60 items drawn with seed 61, as the anchor of the table. Same questions, word for word, same rules for ties, holes and doubts.
For "true", the word of Sonnet counts for half and Codex for half by a table of the same form, made of the answers of the old draws: what Codex calls wrong when Sonnet does, and when not.
**Has the reader moved?** 40 items of the first answers (20 long, 20 short, seed 26) are mixed in the sheets of `duplicates`, unmarked. If Sonnet calls useful 10 points fewer of them than it did, it is said beside the verdict, and changes nothing in it.

**Program**: `3db493e4`, named before anything of the draw is run. Repositories in the draw's order: 535, of which the first 110 with 220 commits or more give `check` and `guard`, and the first 360 the removals. Scripts of the draw and of the verdict, and the order, written before: sha256 `a7dc45b59e00`, `3b263738883c`, `ccd210c9b5df`.

**Drawn on 31 December, before any answer.** 535 repositories read, 360 for removals, 110 histories for `check`, 108 for `guard` (two stopped). 984 items and the 40 old ones, in 26 sheets.
- **Unused code under 50 copies: 24 items where 70 were wanted.** 108 were passed over because the count of unused code had read them; all 535 repositories were gone through. That group is told with its 24. All the others are full.
- One repository gave a line without a pair among those of `check`, which shifted the ones after it: they are now matched by their number. The script of the draw changed for that alone, before any sheet was given: `927f2086ed96`. The verdict's is the one named above, `3b263738883c`. The sheets: `4f70efb2b7d8`.
