# Are the figures that sci tells right within 5 points? The rule of the fresh draw

Written on 30 December 2026, before any repository of this draw was chosen, cloned or read; changed once, still before (last section). Program: the commit of v5 that holds the
wider list of files for every command. Its name is written here before the lists are made, and it does not change until the verdict.

Program: **9921979f** (v5, 30 December, 02:31 UTC), written before the lists.

v5 may still change before the readers are launched (the order of a list, how many corrections are found). What is measured here is the figure told for a kind of finding. So a later program counts as the
same one, kind by kind, only if a repeat on the same repositories gives the same findings of that kind within 2 %: of all that either program tells of the kind, at most 2 in 100 are told by one of them
alone. A finding is the same when it has the same places (file, name and first line of each). A kind that moves more is drawn again, or its result is told as that of 9921979f and of no later program.

## What is asked

sci tells the share that readers found for the kind of an answer (`crates/sci-app/src/measured.rs`). The kinds told by default, put
together by the figure they carry:

| Band | Told | Half of its items | The other half |
|---|---|---|---|
| A | 57 to 58 % | `duplicates`, under 8 statements (57) | `guard`, each alert (58) |
| B | 72 to 73 % | `check`: the function to reuse (72) | `audit`, unused code (73) |
| C | 77 to 81 % | `audit`, copies (77) | `duplicates`, 8 statements or more (81) |
| D | 92 % (not told yet) | `unused`: what it takes out, right to take out | the whole band |

**Band D is the part at 90 % of the goal.** `sci unused` tells no figure today, only "safe to remove". The figure to test is the one that two readers gave on 92 removals (84 and 85 of them, 92 %), for the
same question. It is another thing than the 73 % of `audit`: 73 is how often that is worth a line in a short list, 92 how often nothing is lost by it. The draw before those 92, on an earlier
program, gave 85 % to one reader. The answers on Java, Kotlin and Swift (93 to 98 %) are to another question, whether it is true that nothing uses it, and are not added to these.
Left out, and said each time: `fix` (74 %: the draw of its own team decides), what only `--all` shows (32 % and 49 to 70 %), an item that carries
no figure, and the chances that `find` and `check` still take from the model as it is (functions that may do a part, functions of libraries, what is
under the limit of an alert): nobody ever read those.

## How many

The figures of `measured.rs` are the mean of two readers, Codex and Claude Sonnet. From the answers already given: spread of that mean 0.35 to 0.45 (0.26 for D), likeness between two items of one
repository 0 to 0.39. For half an interval of 5 points at 95 %: A 353 items, B 299, C 293, D 144.

**A 360, B 300, C 300, D 150: 1,110 items.** Each half of a band has half of them (180, 150, 150), known to about 7 points on its own.

What it can tell: a figure that is right is found right 95 times in 100, one that is 5 points off about 50, one that is 10 off about 3. Four right figures pass together 81 times in 100.

## Which repositories

- `pool4.jsonl`: the rule of the three pools before it (a licence, 60 % of the last 100 commits signed by a coding agent, 40 commits at least), other dates, no owner of
  an earlier pool, of the open corpus or of the sealed list. The free ones of `pool3.jsonl` are left to the other teams.
- In the order of `sha256("chance15:" + owner/name)`. Any repository named in the lists of what was used is passed over, and counted.
- Left out by name: the six that the hostile users of day 5 took from this pool at 01:47 UTC on 30 December, before any draw here (`hostile/day5.json`), and whatever the
  corrections by an agent take from it (`lighten/fifth.json`), as that file stands when the lists are made; whether it was there, and how many names it took away, is told with the draw.
- `duplicates`, `audit` and `unused`: the first 360 at the commit of the pool. `guard` and `check`: of the same order, the first 100 with 220 commits or more; `guard` on 20 commits each as its protocol draws them, `check` on the last 200.
- A repository that cannot be fetched, or on which sci fails, is told and not replaced. If a half has too few items, the next 60 of the order are run, for that half alone; after 480 it stays as it is, and its
  interval says so.

## Which items

- At random (seed 15) among all those told by default with a figure, whatever their rank: 2 at most of one repository for each half; 4 for unused code in `audit` and 3 for the guard, whose items are few and not alike within a repository.
- Band D: what `sci unused --patch` takes out, which is what its list calls "safe to remove"; one answer with what falls with it; those that only drop the word `export` are left out. The 92 of the figure were
  drawn when the command also took what the list tells to look at first (today with `--all`): 92 may be low for what is left, and the figure is tested where the user would read it.
- An item of `audit` and one of `duplicates` that share two places are one: it stays in `audit`, and another is drawn.
- Repositories are taken in their order until the half is full, not all of them thinned: who comes later is not opened.

## Who reads, and what they see

- **Sonnet reads all**, 1,110. **Gemini Helium reads every second sheet** of each question, those of odd number, about 555. **Codex reads 60 items** drawn at random (seed 60) in what Gemini reads: 9 of each
  of `duplicates` short, `audit` copies, `check` and removals, 8 of each of `duplicates` long, `audit` unused and `guard`.
- The questions of the answers that made the figures, word for word: `useful.py` for `duplicates` and for `audit`, `batches.py` for `check`, `guard/verdict.py` for `guard`, `trim/ask.py` for removals. No
  chance, rank or version is shown.
- One sheet, one session; 120,000 characters at most. Items are mixed over the sheets of their question.
- Useful = `useful`, `reuse`, `stop`, or `no` to "should it have stayed". Everything else is not.

What each is for. The figures are "Codex and Sonnet", so a third reader cannot take the place of one of them as he is: he would be measured, not sci. But the word of Sonnet alone explains 81 to 86 % of the
spread of their mean, and what Codex says after it is known from 958 items that both have read:

| Useful for Codex | when Sonnet says useful | when not |
|---|---|---|
| `duplicates`, long | 113 of 116 | 16 of 36 |
| `duplicates`, short | 70 of 78 | 16 of 68 |
| `audit`, copies | 113 of 118 | 14 of 39 |
| `audit`, unused | 43 of 51 | 1 of 13 |
| `guard` | 28 of 29 | 10 of 29 |
| `check` | 191 of 197 | 33 of 92 |
| removals | 83 of 84 | 2 of 8 |

- **First measure, the one that decides**: each item counts for the mean of Sonnet's word and of the share of this table.
- **Anchor**: on the 60, Codex's words against those shares. When the 95 % interval of the mean difference leaves out zero, the table no longer holds: the difference is added to the share of every item, and it is said.
- **Second measure**: over what Gemini read, the mean of Sonnet's word and Gemini's, less half of what Gemini gives more than Codex on the 60, all questions together (60 are too few for each). It is known to about 8 points.
  It does not make a figure right. It can take a verdict back: when its interval leaves out the figure told and it is more than 5 points off, the band is "not decided".

## Ties, holes and doubts

- **Two readers disagree**: each word counts for its half. No other reader is called, and they do not talk.
- **A reader hesitates**: the questions say it already, the less favourable answer.
- **No answer, or two for one item**: asked once again, alone with the others in this case, in a new session. Still none: not useful.
- **A sheet whose answers miss more than one in ten**: read again whole in a new session, the first reading is thrown away, and it is said.
- **Exactly 5.0 points**: within. Gaps are taken from the figure as it is printed and the share not rounded.
- **Two repositories or items with one hash or rank**: the order of the letters.
- A sheet is never read twice to choose the better reading.

## The verdict

A half is the mean of its items by the first measure. A band is the mean of its two halves, and its figure the mean of the two told. Intervals: repositories drawn again 10,000 times, and the rows of the table with them.

1. **Held** when each of the four bands is within 5 points, D included. Held but for one: "three of four", never "held".
2. **Next step** when each is within 3 points. The interval is as wide as 5: this is said as a finding of this draw, not as a proof.
3. **Proven** is a stronger word, used for a band only when its whole 90 % interval lies within 5 points of the figure.
4. Each half has its own gap beside it. One more than 10 points off is told as wrong even if its band is held: two errors that cancel are not a right figure.
5. Told beside it, without a bar: each reader alone, the gap by language.

If it is missed, the figure that is wrong takes the share of all the answers of both draws on what the program still tells, and is told with its range. That is a measure, not a curve; it is **not** then held: that needs another draw.

## What was changed before the draw, and why

The first writing (08b728e5) had Codex read half of the items, and no band at 90 %. No repository was drawn yet, no answer asked.

- Codex has too little left this week for 550 items: 60 for it, and Gemini Helium for the half.
- Gemini does not decide, because its words are not those the figures were made of. On 120 lines of `audit` that all three read, it calls 84 % of the copies useful where Codex says 79 and Sonnet 76, and 73 %
  of the unused code where they say 67 and 80; on the 92 removals 87 are right for it, 85 for Codex. On corrections it accepts nearly all. Its bias on `duplicates`, `check` and `guard` is not known.
- With Codex on 60 items only, a band would be known to 8 points by them alone. The table above, from answers given before, brings that back to 5; it supposes that the two readers still part as they did, and the 60 are there to check it.
- Band D was added: something is measured at that height, and nobody tells it to the user.
- The program is a later one: the lists change tonight.

## The draw, 30 December, 02:32 to 05:20 UTC

- 599 repositories in the pool; six left out, all of day 5; `lighten/fifth.json` was not there, and what is there of that trial names none of the pool. 593 left, the first 360 read: none failed to
  be fetched; `sci unused --patch` gave no answer on one.
- 100 histories for `check` and `guard`; one has too few commits that count for the guard. The guard gave 153 items where 180 are wanted, so it was run on the next 60 histories, as written: 180.
- All seven halves are full: 1,110 items of 190 repositories. The number of sheets of each question was made even, before any reading, so that every second sheet is half and none is over 120,000 characters.
- The sheets were made and checked for form by the program that made them; nobody has read an answer.

## The same draw with d5576dc2, 30 December, 18:00 to 21:00 UTC, before any reader

The program changed before the readers were launched, so both were asked on the same 360 repositories and 160 histories (`again15.py`).

| kind | told by 9921979f, by d5576dc2 | told by one alone | of the items drawn, no longer told |
|---|---|---|---|
| duplicates, long | 9,180, 8,806 | 9.5 % | 11 of 150 |
| duplicates, short | 8,624, 8,475 | 6.9 % | 12 of 180 |
| audit, copies | 674, 700 | 8.1 % | 3 of 150 |
| audit, unused | 384, 395 | 3.3 % | 1 of 150 |
| guard | 350, 347 | 3.7 % | 5 of the 251 alerts of the repositories drawn |
| check | 4,767, 4,767 | 0.5 % | 0 of 150 |
| unused, removals | 2,495, 2,447 taken out | | 6 of 150 |

By the rule above all but `check` moved more than 2 %. No answer existed, so the whole draw was made again with the same order, seeds and script, from what d5576dc2 says; the figures told have not changed.
Every half is full again: 1,110 items, 32 sheets for Sonnet, 16 of them for Gemini Helium (544 items), 5 for Codex (60 items). The first sheets are not used.
