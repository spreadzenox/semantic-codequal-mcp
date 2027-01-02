# From what chance `sci audit` states a line

Written on 28 December 2026, before the second blind draw of the first ten. The first draw (e68c5d7, one reader so far, 120 lines of
88 repositories) found 42 % useful where 61 % was said, and no better at ranks 1 to 3. What was done then: 119 lines of 120 were copies, and among
the sure ones the longest came first, which put parts of large functions before what is clearly the same.

## Aim and choice

A line is stated from **0.8**. The list as a whole is **expected at 85 % useful or a little more**, mean of two readers. It may hold one line, or none.
The figure of a line is now what readers said of its like, not what its source thinks.

| line | read | useful, mean of two readers | figure |
|---|---|---|---|
| copy, chance of the family 0.65 and more, 12 lines at least in each place | 70 | 95 % | 0.88 |
| the same, 0.6 to 0.65 | 6 | 58 % | its own: not stated |
| any other copy, 0.5 and more | 133 | 55 % | its own, 0.79 at most: not stated |
| unused, JavaScript and TypeScript | 55 | 92 % | 0.91 |
| the word `export` that can go | 36 of these | 96 % | 0.79 at most: not stated |
| unused, Swift; C# | 18; 17 | 94 %; 94 % | 0.91 |
| unused, Kotlin | 14 | 100 % | 0.95 |
| unused, Python; Rust | 22; 12 | 75 %; 75 % | 0.76: not stated |
| unused, C and C++ | 46 | 60 % | 0.61: not stated |
| unused, Go | 14 | 39 % | 0.48: not stated |
| unused, PHP and the rest | 2 | | 0.70: not stated |
| a file that exists again, cut or inside another | 3, by their author | | 0.80, a choice |
| files or folders that are copies | 0 | | 0.70 and 0.30, a choice: not stated |

- **Copies**: the first ten of `sci duplicates` on 22 repositories never learnt from, tests left out, read by Codex and Sonnet. Places in migrations,
  measures, trials and examples do not count: 7 such families, 1 useful for one reader. That rule and the 12 lines were found on
  these very answers, so 95 % is too good. On other answers, whose repositories were left out of the learning, the same cut gives 81 %
  (DeepSeek, 13 families) and 1 of 1 (Codex). With the answers on the program 4.0.1 (Codex and Kimi, 32 families at 0.7 and more), length
  helps nothing: 70 %. Hence 0.88, between the two, and an expected 85 % for the list.
  A first setting stated from 0.6: two copies in three of the list were then between 0.6 and 0.7, where only 11 had been read.
- **Unused code**: 200 answers in 133 repositories nobody had opened, Codex and Sonnet. One figure for each group of languages, four answers at 79 %
  added to each: the samples are small. It is not looked for where fewer than five files are of a language that can be stated. Of files in the languages
  that are not stated only the words are read, each as a use. Several things of one file are one line, and files of one folder are joined up to four places. The answers were
  given on single things: a line of six is wrong more often than one of its parts.
- **Exports**: those readers were asked whether nothing uses it, and said yes. The draw of the audit asks whether the change is worth making, and calls a trivial one
  minor. One word that frees no line is told by `sci unused` and by `--all`; no reading says that it belongs in ten lines.
- **Corrections that can be written now do not raise a copy.** They were asked for on 124 repositories: 68 corrections in all, 3 of them on families that were
  read. The two readers would have taken about 70 to 80 % of the corrections drawn elsewhere as they are, under the floor, and asking costs 23 s at the 90th percentile.
- **Slow code read from the text has no figure**: its order was no better than luck. `--all` shows it last and says so. What `sci slow --run` counts may enter after
  a blind draw.

## Order and share

The longest first, among lines that are all above the floor; what frees no line comes last. No order was ever better than another here. At most half of the lines come from one source
while another has something above the floor.

## What decides

The draw of the coordinator, on other repositories: 80 % useful for the mean of both readers as a first step, 90 % as the goal, and one line or more in 60 % of
the repositories. The floor is not moved on the answers of that draw without another one after it.

## Before the draw: counts and time on material already open

On 124 repositories that taught the order or were read before (not a measure of what is right): 101 have a line or more (81 %), 3 at the median, 31 have ten; 98 have a
copy, 29 something unused. The 44 copies of the list that had been read there are useful at 92 %; they are among those that chose the limit.

Time of the first list after the index, on free runners of four processors:

| | median | 90th percentile | slowest |
|---|---|---|---|
| those 124, four at once | 0.6 s | 2.8 s | 5.9 s |
| the 104 of the corpus, four at once | 3.0 s | 11.1 s | 30.9 s |
| the 12 slowest of these 104, one at a time | 3.5 s | | 6.1 s |

So 10 s at the 90th percentile holds for who runs it alone, and not on a runner that does four at once. The second list takes 0.1 to 2.9 s.

## 29 December: the second draw, and what is stated since

Written before the third draw. The list above (fc7e3ba), 120 lines of 84 repositories: Codex 88 useful (73 %), Sonnet 71 (59 %), mean 66 %, both 61.
The 80 % was missed, and the 85 % expected above was too much by far. What changed, found on those very answers and so to be proved on others:

- **No twins**: files or folders that are copies, or a file that exists again cut in parts. Of three, one useful for one reader.
- **Copies in different files only when 85 % of their lines are the same**, in order, blanks and indentation apart (the first two places).
  Of the 22 that were not, 4 were useful to both readers. Within one file it did not matter: 34 of 50.
- **15 lines at least in each place**, not 12: of the 19 that go, 6 were useful to both.
- `--all` still tells them, with the reason in a word: `short`, `too different`, `twin files`, `test or example`, `doubtful`, `doubtful in this language`,
  `only an export`, `not measured`.

On the answers that chose them the three give 84 lines of 63 repositories, Codex 79 %, Sonnet 75 %, mean 77 %: expect less. On the 70 copies of the
table above neither the 85 % nor the 15 lines told useful from not. A copy stated is given 0.80 until the next answers are in.

**Bar of the third draw**, 160 repositories nobody opened, 120 lines, two of one repository at most: mean of the two readers 80 % or more, each 70 % or
more, and a line or more in 60 % of the repositories.

## 29 December, later: what one function would cost

Written before the fourth draw. The third (99c570e, 120 lines of 95 repositories, one reader): Sonnet 74 useful (62 %; copies 55 of 96, unused 19 of 24), 2 wrong.
70 % for each reader was missed, so the second did not read it. Asked then which fact decides and what the change would cost, the same reader would make
51 of the 120. That is a harder question, not chance: given the same sheets again it answers the same 93 times in 100 (the coordinator's check).

What it said of the refused ones was turned into facts that sci computes, and each was tried on the second and the third draw together. Each reason
below is what `--all` says. Useful for Sonnet, second then third draw, copies that the rule of the third draw would state:

| state a copy only when | kept | useful, all copies before: 69 %, 57 % |
|---|---|---|
| at most one value from outside the functions differs: literal, call, field, type (`many values differ`) | 43, 60 | 74 %, 73 % |
| at most three statements differ (`many statements differ`) | 47, 82 | 68 %, 61 % |
| all the places are in one folder (`in two folders`), and are nobody else's code | 52, 83 | 71 %, 61 % |
| all of them, and 8 statements at least in each place (`short`) | 21, 38 | 86 %, 87 % |

- **Nobody else's code**: `scripts`, `templates`, `experiments`, `Samples~`, parity tests, the drivers of a chip maker, libraries of one header. Too few to be measured.
- **Unused**: 6 lines at least, and nothing in examples and samples.
- Whether `sci fix` can write the correction was tried first: 18 of 24 useful, but it writes 24 of 191. Two packages were met three times in 191. The number of
  values alone is what counts most.
- With both kinds of lines the list is right for Sonnet 34 times in 39 on the second draw (Codex: 31) and 49 in 58 on the third. These answers chose the
  limits: **expect 75 to 80 %**. A line or more in 62 % and 71 % of these repositories.

**Bar of the fourth draw**, 160 repositories nobody opened, 120 lines, two of one repository at most: each reader 70 % or more, their mean 80 % or more,
and a line or more in 60 % of the repositories.

## 29 December: the fourth draw

812d20b, 160 repositories nobody opened, 112 with a line or more (70 %), 120 lines of 92 of them. Sonnet: **92 useful (77 %)**, 28 minor, none wrong; copies 50 of 67,
unused 42 of 53. The three draws in their order, same reader and same question: 59 %, 62 %, 77 %. **Codex: 81 useful (68 %)**, 38 minor, 1 wrong; 61 %
for both, 72 % for the mean: the bar is missed. Copies 56 of 67, unused 25 of 53. The readers part over small unused code: under 16 lines Codex 1 of 19, Sonnet 15; from 16 on
24 and 27 of 34.

Two facts were added after it, not measured on other answers: code under the licence of somebody whom the licence of the project does not name (two of the 28,
harfbuzz; one of the third draw, a driver) and the components that a generator writes into a project (`components/ui` beside a `components.json`; three of the 28).

Each line now carries the share both readers found in this draw for its kind, 79 % for copies and 75 % for unused code, in place of the 80 to 95 % that choose it; what is held back carries its reason and
no figure (../shares/RESULTS.md).

## 29 December: the fifth draw, written before the clones

- Unused code under 16 lines is no item of its own. Two pieces or more make one item together when they reach 16 lines; no reader was shown such an item, so it carries no figure.
- Of the 20 lines of the fourth draw that neither reader found useful, the only cause a rule can see without a number is code of somebody else: ten at least. So a file whose own head
  names a holder whom neither the licence of the project nor the name of its folder does is held back too. On the 360 lines of the last three draws it takes away two more, neither
  useful, and no useful one. A "copyright holder" in the text of a licence is no longer taken for a name.
- The others (two variants kept on purpose, a page and its test, a type kept for later, probes) have no common sign.

**Bars.** 160 repositories nobody opened (the order of a hash), 120 lines, two of one repository at most. Useful for each reader: 80 % is the step, 90 % the goal. Wrong: 2 % at most.

**What it gave** (4d0617a; 91 of the 160 keep a line, 57 %; 120 lines of 81 repositories; 90 copies, 30 unused):

| | useful | minor | wrong |
|---|---|---|---|
| Sonnet | 92 (77 %): copies 68, unused 24 | 24 | 4 |
| Codex | 91 (76 %): copies 71, unused 20 | 25 | 4 |

**The list: missed**, for the step of 80 %, the goal of 90 % and the 2 % of wrong ones, and too short for the bar of 60 % of the repositories.

**The list once an agent has read each place.** Written after Sonnet had read and before Codex had: the lines Sonnet called useful are what an agent that sorts would keep; held if
Codex calls 90 % of them useful and 2 % at most wrong. Sonnet kept 92 of 120. Codex, who did not know: **84 of 92 useful (91 %), 1 wrong (1 %). Held**, by one line, between 84 and
95 % at 95 %. It is one model that sorted, with the question of a reader, not an agent at work with the sentence that `sci audit` now gives it.

## 29 December: a wider list for agents, proposed

`sci audit --wide` is in no help and no tool: the list, then what half of its readers or more called useful, 25 lines. What it adds, with the share both readers found before:
copies under 15 lines or 8 statements (59 to 84 %), those of a family between 0.5 and 0.65 (4 read), those where four statements or more differ (61 %), unused code of 16
lines or more in the languages where `sci unused` was right 6 to 8 times in 10 (about 50 to 60 %, by a product, not read). What stays out was under a half: two folders (46 %), several
values (48 %), another text (18 %), examples and the like (43 %), unused code of a few lines (42 %), twin files.

**Bars, written before the draw.** 40 repositories of agents that nobody opened or wrote down, three of each of thirteen languages and one more, in the order of a hash. A first
reader sorts all the lines without knowing which are of today's list; a second one, of another family, judges only those it kept. The wider list is worth switching on if
- 90 % or more of the lines kept are useful for the second reader, and 2 % at most wrong;
- per repository, the lines kept and useful are at least twice those that the same sorting gives of today's list, on the same repositories.

**The draw** (228ab27). The 40 repositories give 569 lines of the wider list, 86 of which are today's. All of them would be too much to read: at random, two of today's at most and five of
the others for each repository. Each line stands for as many as were left of its repository and its sort; both bars are counted so, and the plain counts are said beside.


**What it gave: missed.** Sonnet, who sorted, kept 107 of the 203 lines drawn. Gemini, the second reader, found 88 of them useful: 82 %, 81.1 % by weight (67 to 92 at 95 %), 1 wrong
(0.3 %). Per repository, 6.08 lines kept and useful, 1.62 for today's list: 3.7 times (3.0 to 5.2), so the second bar was held.

## 29 December: the wider list without the shortest copies

Seen after the fact, on the answers above. The short copies are the cause: 39 useful of the 55 kept, and 49 of 52 for all the rest.

| short copies that the first reader kept | useful for the second |
|---|---|
| 8 statements or more, but a place under 15 lines | 18 of 20 |
| under 8 statements | 21 of 35 |
| two places / three / four or more | 27 of 37 / 3 of 9 / 9 of 9 |

- **The cut: a copy of under 8 statements is no longer in the wider list**; one of 8 or more that takes few lines stays ("few lines"). It is a limit the program already had, not one fitted here.
- Three places or more do not hold (12 of 18). Four or more do, but beyond the limit above that is 5 lines, too few to make a rule of.
- Leaving out every short copy would give 94 %, and only 2.0 times today's list.

The program with the cut, run again on the same 40 repositories: 9.1 lines for each instead of 14.2 (363 instead of 569); today's 86 do not change. Of the lines drawn, 108 stay, 72 of them kept,
**67 useful: 93 %, 90.9 % by weight; 4.62 kept and useful per repository, 2.8 times today's**. 48 lines came in under the limit of 25 in place of those that left, and nobody has read them.

These answers chose the cut, so they do not prove it. Drawing the repositories again, it holds both bars 6 times in 10, and a new draw usually gives a little less.

**Bars of the new draw, written before it.** The same two. 40 other repositories that no team opened or wrote down, three or four of each of twelve languages (two of Java, no Swift: none were left), in
the order of a hash; two of today's lines at most and five of the others for each, weighed as before. Gemini sorts, Codex judges what it kept. The wider list is worth switching on if
- 90 % or more by weight of the lines kept are useful for the second reader, and 2 % at most wrong;
- per repository, the lines kept and useful are at least twice those that the same sorting gives of today's list.

If the first bar is missed again, the list is not cut a third time on such answers: it stays off.

**The draw** (be9ca64). The 40 repositories give 393 lines of the wider list, 110 of which are today's; 33 of them have a line or more. 158 lines drawn, 39 of them today's.

**What it gave: missed again.** Gemini kept 100 of the 158 lines, Codex found 87 useful, none wrong: 82.7 % by weight (73 to 93 at 95 %), bar 90 %. Per repository 5.53 lines kept and useful, today's list
1.91: 2.9 times, held. The list stays off.

## 29 December: copies alone, a third attempt

The page above says that the list is not cut a third time on such answers. This is a third cut on such answers, asked for all the same because the claim is narrower: not "the wider list" but "its copies".
So whatever it gives is told with the two misses before it, and the wider list as it was measured stays missed.

**What may be in the first ten**, from the lines that the last draw's sorter kept (useful for Codex):

| kind | kept | useful | |
|---|---|---|---|
| copy, stated today | 31 | 30 | in |
| copy, "doubtful" | 10 | 10 | in |
| copy, "few lines" (8 statements or more) | 12 | 12 | in |
| copy, "many statements differ" | 31 | 28 | in |
| unused, stated today | 6 | 3 | out |
| unused, "doubtful in this language" | 10 | 4 | out |
| the same constants or data in several places | 0 | 0 | out: no such line has ever been in this list |

- Unused code held its bar elsewhere for another question, whether it may be taken out safely. Here it is whether that is worth a line of ten: 7 of 16, and 17 of 28 with the draw before.
- Constants and data are told by `--all` alone. Read on their own they were useful 62 and 49 times in 100. Nothing here lets them in.
- What the wider list leaves out stays out: under 8 statements, two folders, several values, examples, twin files.

**The list**: `sci audit --wide` (fe203ffa), its copies in its own order, the first ten. The program does not do it yet: a script takes the other lines away, which changes neither the copies nor their order.

**The draw**: repositories that no team wrote down or opened, one of each of eleven languages in turn, in the order of a hash (no Java, no Swift: none are left). The first eleven that have a copy to show are
read; those before them that have none are counted and told. Nine in reserve for that, and what is not needed is not opened.

**The readers**: a fresh Sonnet for each repository reads its list with the question of the last draws, and what it calls useful is kept. One judge then reads all the kept lines, mixed, without knowing that they
were sorted. The question is the same. It is Codex; if Codex is kept for something else, DeepSeek. This is chosen before the sorted lines are sent, and there is one reading: no second judge after a miss, none to confirm.
How severe each is, on the 68 copies of the fifth draw that Sonnet had kept: Codex 64 useful, DeepSeek 61, Gemini 67. Gemini also accepted the four that Codex refused, so it does not decide here. DeepSeek is
the more severe one: its figure is taken as it is, with no correction, and a miss by it is a miss.

**Bar.** For each repository, the share of its kept lines that the judge calls useful; their mean, one repository one weight, is **90 % or more**. "Wrong" counts as not useful and is told. With kept lines in fewer than
six repositories there is no verdict.

**What it can prove.** Some 45 lines. The two last draws, counted this way, give 91 % and 97 %: seen after the fact. If the lines were useful 95 times in 100 the bar would hold 88 times in 100; at 90, 57; at 85, 26; at 80, 9.
Held, it makes "under 80 %" unlikely and does not show 90 % by itself; the interval is told with it.

**The draw** (rule: 7d9c37eb, before it). The eleventh repository with a copy to show was the fourteenth in the order: three have none. Eleven lists, 62 lines: 3, 10, 10, 5, 1, 10, 7, 3, 2, 1 and 10; 14 of them are in the list of
today. Nine languages, C and C++ twice; no Ruby and no TypeScript. A repository of one line weighs as much as one of ten: that was written before, and one refusal in the two smallest would cost 9 points.
