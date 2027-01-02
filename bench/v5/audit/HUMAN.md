# What human reviewers asked for: does sci say it?

Written 2026-12-30, before sci read any of these repositories. All our other truths were given by models.

## 1 and 2. GoodCodeBench

**Source.** arXiv 2612.07307 (CC BY 4.0); data github.com/PeiYangLiu/GoodCodeBench, whose LICENSE is MIT and whose README says that it covers the metadata too. Taken: data/tasks.jsonl and
data/prompt-enrichments.json. No image, no patch. The comments stay on this machine, names of people taken out.
What the paper says of its choice: "a localized human review comment requesting structural improvement followed by author commits on the same pull request". It does not say how bots were left out, nor who gave the categories.

**Which tasks.** The 20 whose category is duplication, and those whose comment names a function, class or block that exists and does the job. I read the 100 comments for it. Kept when all three hold:
sci reads the language; the comment points to two pieces of code or more that exist at the commit under review; writing it once, or calling the one there, is what is asked.

| left out | why |
|---|---|
| tessellation 1398, scala-js 5205, metals 5982 | Scala, not read by sci |
| picongpu 5493, sentry-rust 479 | repeated guards or `cfg` lines, no code repeated |
| hiero-mirror-node 6034 | the same values twice in a list made while running |
| ci-dokumentor 186, OpossumUI 987 | "follow DRY", "split this": no second place is meant |
| thunderid 958 | a copy that others would have to write one day |
| go-azure-sdk 753 | constants to be moved, nothing is there twice |

**Places.** For each task, the pieces that the reviewer meant ("members"), as file and lines at the commit under review: human/gold.json. The comment is of a person; the lines were found by a model (me) with the comment
and the code, before any run. `kind`: copy (the pieces repeat each other), helper (one exists and the other should call it), data (fields or lists of names).
`doubt` marks those where I had to guess the second piece.

**A finding matches** when two of its named places touch two different members. A place touches a member when it is in the same file and
- half of the member, or more, is inside the place, and the place is at most five times as long; or half of the place, or more, is inside the member;
- for the hook, which gives a name and not the lines of what is written: the name is that of the member, or of a function inside it.
A place that is only counted ("+3") does not match. A finding with one right place and another partner is written down as "half", and is a miss.

**Four ways, counted apart.** Program ad4db989, on a clean copy of the commit under review.
1. `sci check --base <merge base>`: its alerts.
2. The hook: from the merge base, each file that the change adds or alters is written once, in the order of git; what the hook answers at each write. What it says at the end of the turn is counted beside it, not in it.
3. `sci duplicates --list`: among the 300 it gives. The rank is the number of the line. Beyond 300, the rank is told but it is a miss.
4. `sci audit`: its ten.
With each: how many things it said in all, since a tool that says everything finds everything.

**Said for each way**: found of all; found of those of kind copy and helper; with a 95 % interval. No bar: the set is too small to hold one, and nothing was known before. It is a level, not a pass.
Then I read the misses and give a cause to each: not read (file or language), read but no searcher finds it, found but ranked or filtered out, not the same code (the reviewer asks for a design).
Whatever is learned from these cases can no longer be measured on them.

## 3. Our own collection

Written before collecting. Public repositories, a licence that allows copying (MIT, Apache-2.0, BSD, ISC, MPL-2.0, Unlicense, CC0, 0BSD, Zlib; GPL kinds are read here but nothing of them is published), 5 stars or more, the languages of sci, not a fork,
not archived. Dropped by script without printing a name: the sealed ones, and those that a team already uses.
- A review comment on a line of a pull request, first of its thread, by an account that is a person: type User, no "bot", "[bot]", "copilot", "coderabbit", "sonar", "codecov" and the like in its name, none of their usual marks in the text, and not by the author of the
  pull request.
- It says that the code is there already: "we already have", "already exists", "there is already", "duplicate of", "duplicated", "reuse", "there's a helper", "same as in", "copy of", "instead of duplicating" (whole list in human/collect.py).
- The commented lines are gone from the last commit of the pull request, and that commit came after the comment.
- The second place is resolved by script when the comment names it (`name` in backticks, a path or a link): it must exist in the code at the commented commit. The others are kept, marked "to be read", and not counted until a reader has placed them.
- The year is kept: until 2022 no comment can have been written by an assistant; the figures are given for these apart.
150 cases, three of one repository at most. Halves by sha256("human:"+repository): the first is looked at, the second is closed: nobody reads it, its cases are only counted.
Read only, within the limits of the API; nothing is posted; no name of a person is stored.

## 4. Slow code, for the slow team

The same source and the same tests of the person and of the change that follows, with other words: "N+1", "in a loop", "on every render", "on each request", "cache this", "called for each", "quadratic", "O(n". 100 cases, the same halves, in slow/human.jsonl. Collection only.

## What it gave (ad4db989, 17 cases, one run)

| | by the rule | read by hand | how much it says |
|---|---|---|---|
| `check` on the change | 4 of 17 (10 to 47 %) | 4 | 17 alerts in all, on 7 changes |
| the hook at the write | 2 of 17 (3 to 34 %) | 3 | 9 refusals in all |
| `duplicates --list`, first 300 | 11 of 17 (41 to 83 %) | 9 | up to 300 lines each |
| `audit`, its ten | 2 of 17 (3 to 34 %) | 2 | 76 lines in all |
| one of the four | 11 of 17 (41 to 83 %) | 10 | |

Copies and helpers alone (15): 4, 2, 9, 2 and 9 by the rule. The 95 % intervals are wide: 17 cases.

**Where the rule and the reading part.** I read all the matches.
- Hook, jsonrpsee: it names the right closure at the line it had before the write, the rule compares with the lines after. One more.
- List, smithy: what it joins is two lists of parameters, not the two classes. One less.
- List, duckdb 9909: at 160 it joins two other functions of the same files; the lines that were commented come at 853. One less. (`check` and the hook name the commented lines.)

**Rank in the list**: 3, 6, 12, 25, 45, 53, 107, 109, 116, 160, 274; and beyond 300: 1743 (ain), 2391 (mfem). **Among the lines that touch a file of the change, the same eleven are all in the first 24**, on lists of 3 to 217 lines.
Seen after the fact.

**Causes of the misses**

`check`, 13 misses:
| cause | cases | |
|---|---|---|
| the pieces are parts of long functions: arms, branches, a few lines | 6 | rip-sim, wasm, nexus, ain, subxt, kubernetes. The list has three of them in its first 300, and `audit` says rip-sim |
| not the same code: the reviewer asks for a design, or for another function to be used | 3 | singularity (one value and a vector of them), duckdb 28206, smithy |
| fields or lists of names, no function | 2 | extensions, RepoSense; the list has both |
| functions of a few lines each | 2 | mfem (said among the small ones, not as an alert), iroha (not said) |

The list, 6 misses: found and ranked after 300 (ain, mfem); not the same code (singularity, duckdb 28206); one call or six lines (subxt, kubernetes). None was unread, and in none of them is the language the cause.

**A helper exists and is not called** (3 cases): none is said by `check`, the hook or `audit`, and none is in the first 300. One is found (ain, 1743): the helper is rewritten inside a function of some 160 lines.

**What it does not show.** Whether the rest of what sci says is right: a reviewer writes down what bothers them, not all there is. The two pieces were placed by a model from the words of a person.
These 17 may no longer measure a change made because of them.

# The list of a change (`sci check --list`)

Written on 30 December before the program had run on any case of our own collection.

**What is measured.** `sci check --base <where the pull request left the main branch> --list`, on the commit that the reviewer commented. At most 30 lines, those of `sci duplicates --list` that touch an added or changed line of the change, in the order of the list.
Nothing of the order, of the files read or of the searchers is changed for it.

**The cases.** Those of our collection, `human/follow-dup.jsonl`: the comment says that the code is there already, and the commented lines were gone at the end. The second place is needed to count:
- by script, for both halves: in the sentence that says it is there already (`DUP` in human/collect.py), the comment names a function, a class or a constant (in backticks, before `()`, or a word such as `fooBar` or `foo_bar`) that the repository defines at that commit, in one to three places, not all of them inside the commented lines; or it links to lines of this repository. The lines of a definition go down to the first line that is not further in.
- by reading, for the open half only: I read the comments that the script could not place. What is not about a second place of this repository ("reuse the buffer", a function of a library) is not a case, and is counted apart.
The first 75 cases of an open half were read before any run: 23 were about a second place of the repository, the others were not ("reuse the connection", "same thing here"). Too few to count by script. So the cases are drawn again from the same comments and from more pull requests, with one more condition: the name or the link is what the words are said of
("reuse `x`", "we already have `x`", "same as in `x`", "duplicates `x`", "`x` already does"), at most 600 letters, and the commented lines do not say the name themselves (`named` in human/collect.py, file human/follow-named.jsonl). 92 cases: 47 open, 45 closed. I read the 47 before the run: 29 are about a second place of this repository (human/true-open.json), 18 are not.
**Held**: one line shown has a place on the commented lines (or on the function that holds them) and another place on the second place (or on a part of it, or on the function around it).

**Bar**, given by the coordinator: 50 % or more of the human pairs held, and 15 lines a change or fewer on average, over all changes, those without a pair to find included.
The open half first, to be looked at. Then the closed half once, by the script alone: nobody reads it. The rate of the closed half is compared with the rate of the open half of the same kind (placed by the script).
Also given: the share of the changes for which nothing was shown; the lines a change (mean, median); the time of the first reading, of `check` and of `check --list` on the index that is there; the same rate among comments until 2022.
If the order or a rule is changed after the open half, the 17 cases and the open half no longer measure it; the closed half still does, once.

**One more condition, added after the open half and before the closed one**: 250 letters at most, links and code left out. Longer comments speak of several things: of the 28 pairs that the script placed in the open half, 22 were a second place; with it 20 of 21.

## The open half, and what changed because of it

Four runs on the same 47 changes (37 with the condition above, 21 pairs placed by the script, 20 of them true) and on the 17 of before. What each version held:

| version | pairs of the 37 | of the 17 | lines a change (37; 17) |
|---|---|---|---|
| `sci check`, its alerts | 0 of 21 | 4 | |
| the lines of the list that touch the change, 30 at most (before 9921979f was merged for the 17, after for the others) | 8 of 21 | 13 | 17.2 ; 18.5 |
| the same, and the short pieces that the list has no room for (the 17 only) | | 13 | 18.5 (two more lines in all: dropped) |
| 20 at most, with the closest function there | 8 | 13 | 13.9 ; 15.1 |
| 18 at most, with the closest functions there, by their meaning too however large the change (e65f0c2a) | 9 of 21 (43 %, 24 to 63 %) | 13 of 17 (76 %, 53 to 90 %) | 14.1 ; 14.6 |

**None of the pairs that were missed was further down the list**: the cut costs none of them, the search does not find them. What people name in these comments is seldom a copy, it is a helper that was there ("can we reuse `x`"), and what was written instead is a few lines, or a short function that does not look like it.
Two of the 17 and one of the 21 are held by the part of the list in place; the "closest" line adds `IsPVCBlock` (kubevirt). For molstar it names the neighbour, `cantorPairing`, eight lines above the one the reviewer wanted: not counted.
Of the 11 others of the 21: three name a class or a file to take as a model (Catroweb, winsw, PEAT), one a color of a theme, four a helper for a few lines inside a longer function (natalie, comm twice, PEAT), two a short helper that `sci find` gives first when the function is asked for alone, and that other lines leave out in a change of 65 files (snowflake) or that is another function of the same file (molstar), one a converter in the other direction (sogen).

**The three "a helper is there" of the 17.** ain: held, ninth of 13 lines: the helper is found inside a function of 130 lines, and what hid it was only its rank in the whole list (1743). kubernetes: the third of 7 lines joins the function that was written, `resyncStalledWatchersLocked`, and `dispatchEvent`, whose six lines the reviewer meant; the rule asks for a place of 30 lines at most here, so it is not counted above: read, 14 of the 17. duckdb: third, at 3 %: nothing here finds it without saying a hundred others.

**Time**, on the machine of a runner (4 processors), the index being there, after one more edit; and asked again with nothing changed:

| functions of the project | changes (all four sets) | after an edit: median, most | unchanged: median, most |
|---|---|---|---|
| under 2,000 | 42 | 0.2 s, 0.9 (42 under 2 s) | 0.1, 0.8 |
| 2,000 to 5,000 | 23 | 0.8 s, 3.3 (19 under 2 s) | 0.6, 2.1 |
| 5,000 to 12,000 | 27 | 1.4 s, 6.8 (16 under 2 s) | 0.9, 3.9 |
| 12,000 to 30,000 | 28 | 4.7 s, 17.6 (0 under 2 s) | 2.4, 7.7 |
| above | 16 | 10.2 s, 30.8 (0 under 2 s) | 3.1, 9.8 |

The families of the whole project are compared again when a file changes: that is nearly all of it.

## The closed half, once (e65f0c2a, 50 changes, by the script alone)

While the open half was read, more pull requests were searched: 157 cases kept (74 closed, 83 open), 50 of the closed ones with 250 letters at most and a commit to compare with. No rule was changed after that.

- **11 of 29 pairs held (38 %, 23 to 56 %): the bar of 50 % is missed.** `sci check` alone says 3 of the 29.
- **12.9 lines a change on average, median 15.5: the bar of 15 holds.** No change without a line.
- 22 new changes of the open half, run at the same time and never seen before: 4 of 16 pairs (15 of them true as read before the run), 13.7 lines a change. With the closed half, 15 of 45 unseen pairs: 33 %.
- Until 2022: 2 pairs only among the closed ones, 2 held. Too few to say anything.
The closed half is worn out: it can no longer measure a change made because of it.

**Where the rest is.** Of the 35 true pairs of the open half that the script placed, 13 are held. Of the 22 others, 3 are given first by `sci find` when it is asked for the function alone, and lost in the list of a large change; for the 19 others nothing that sci has names the second place, whatever the number of lines.
In them the code that was written is not a function that looks like another: it is one to ten lines inside a longer function, or a class, where a helper with another text does the same ("we already have a helper to do this"). A search from a few lines to a whole small function is what is missing, not an order.
The difference with the 17 of before (13 held, 76 %) is the kind of case: those are nearly all copies.

## After the merge of v5 6f7298e8 (another order of the list)

The list no longer has one chance for all its lines: each searcher has its share. `sci check --list` now follows that order, and the "closest" lines have their share of the 18 in the same way. The closed half cannot say what that changes, being used. On what was seen already:
open half 14 of 37 (13 before the merge), the 17 of before 12 (13: RepoSense is lost, a list of fields), 14.0 and 14.9 lines a change, the times are the same.
