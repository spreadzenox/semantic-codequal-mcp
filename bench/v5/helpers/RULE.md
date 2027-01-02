# From a few written lines to the small function that already does them

Written 30 December 2026, before any repository was mined and before any figure.

## What speaks against the plan

Papers of the last months, read for what contradicts it.

| source | date | what it says | what is changed here |
|---|---|---|---|
| "Hidden Positives", arXiv 2612.33656 | 20 Dec 2026 | of 1,824 candidates that judges found relevant, 1,543 (84.6 %) carried a negative label | "the other functions of the repository" are not all negatives. Those whose body is the helper's up to names count as right; in training a negative that the first round ranks above the true one is left out, not pushed down; precision is read by a judge, never taken from the labels |
| "Embeddings vs. Grep", arXiv 2611.20455 | 16 Nov 2026 | most of the lead of vectors over words comes from an unfair word search: +0.121 falls to +0.034 once whole files are indexed; both together beat either | the plain baseline is given the same windows, the same candidates and its best setting on the open part. A model that does not beat it by 5 points is not shipped |
| "Lost in the Latent Space", arXiv 2610.39519 | 29 Oct 2026 | models that see what code does see less of how it is written (r = -0.93 on 14 models); the small ones find what is written alike | our encoder is smaller than all of theirs. The figures are given apart for lines written like the helper and for lines written otherwise, so that an easy half cannot hide the other |
| AKIRA, arXiv 2606.06912 | 5 Jun 2026 | 166,299 commits of six Java projects give 366 replacements of own code by a call; plain patterns reach 88 % precision | such commits are rare, about 2 in 1,000: thousands of repositories are needed, and rules may be enough |
| "Refactoring by agents", arXiv 2612.17282 | 10 Dec 2026 | none of its kinds is "replaced by a call of what exists"; edits of several kinds are mixed in one commit | the pair is taken from one place of one function, not from the commit |
| RepoReuse, arXiv 2609.35357 | 28 Sep 2026 | shown the function, agents still write it again: seeing is not using | a good rank is not a gain in reuse. This rule measures the finding only, and says so |

Two objections that no paper makes:
- A commit keeps what its author noticed. Authors notice near copies more than the same act in other words, so these pairs are easier than the comments of reviewers. The open pairs of the reviewers are read beside, as a level without a bar.
- A helper made of these very lines ten minutes before is a copy by construction. Pairs whose helper was not there ten commits before are marked and told apart.

## The pairs

A pair is taken from a commit when all hold, by script:
1. one function, same name and file before and after; in one of its blocks, a run of statements that follow each other goes away: 2 to 10 statements, or one of 3 lines or more; 2 to 25 lines;
2. one statement takes its place, shorter, that is a call of a name that the run did not call and nothing else: what it is assigned to was a name of the run, it is returned only if the run returned;
3. exactly one function of that name, that the file can mean, was in the repository before the commit, outside tests, of 40 lines at most;
4. two thirds or more of the names given to the call were read in the run, or it is given nothing. A call on something (`x.name(…)`) counts only on self, this, or the class or file that holds the function.
How alike the run and the helper are is written down and is **not** a condition: it would hand the baseline its answers.
Tests are left out on both sides. At most 12 pairs a repository, and one for each helper in a commit.

Repositories: public, MIT, Apache-2.0, BSD or ISC; none that is sealed, in reserve, held by a team, commented by the reviewers we keep, or read by our present models.
Under 1,500 pairs, all languages together, the work stops and is reported.

**After a first trial** (117 open repositories, 387 pairs by a looser rule 2): I read 14; in 8 the function called did what the lines did, in 6 the call was inside another, or the commit changed what is done. Rule 2 is written as above since: 235 pairs in the same repositories, and of 24 read, 20 are right.
A share of the pairs stays wrong. It is read on 60 open pairs before any model, and told beside bar 1: a search cannot find a function that does something else.

## The three parts

By sha256("helpers:" + owner/name) modulo 3: 0 closed, 1 and 2 open. The open part is cut again for choosing: one repository in five of it is never trained on.
The closed part is mined by the same script and **not looked at**: its number of pairs by language is printed, nothing else, until the count.
A second source, for training only: a small helper written back at the places that call it, with the names given there.

## What is asked, and of what

- **Asked**: the whole function as it was before the commit, as if just written. The program does not know which lines matter: it reads all its windows, of 2 to 10 statements or one of 3 lines or more. The run alone is also asked, as a level.
- **Among**: all functions of 40 lines at most of the repository as it was before the commit, outside tests; not the function itself nor what it calls already.
- **Right**: the function that the commit calls, or one of the same body up to names.

## Bars, on the closed part, counted once

1. The true helper in the first 3 for **at least 50 %** of the commits. A commit with several pairs counts once, by the mean of its pairs. Interval by repository.
2. When it speaks, the first is right for **at least 80 %**, on 100 answers drawn at random over the closed part, one for each repository, read by a judge who does not know the commit's answer. It must speak on at least 15 % of the commits, or there is nothing to ship.
3. At least 5 points above the plain baseline on bar 1; otherwise the baseline is what goes in the program, if it holds the bars.
4. In the program: the hook 0.15 s at most, 4 s for 600 lines written; `check` under 2 s below 12,000 functions; 5 MB more at most.
A bar missed is written as missed. The setting that speaks is chosen on the open part, and frozen with its hash before the closed part is opened.

## The reader of code, kept or not

Written before its result (a trial of one epoch on one fold had run to see that the script works). The reader is the shipped pair reader, taught again on the open pairs. It is added to the trees only if, over the five folds of whole repositories,
- the true helper is in the first 3 for 3 points more, or the share told at 80 % right by the commit is 3 points more;
- and it takes less than 1 s more for one change on the processor of a laptop, and the program grows by 15 MB at most.
Otherwise the trees go alone.

**First count, wrong, and corrected on 30 December.** The reader was first said to bring 5.4 points in the first 3 (59.4 to 64.8 %). For the training, the text of the true helper had been written down
wherever the search had put it, where the others had theirs down to the 24th only: having been read at all gave the answer away for 596 pairs of 5,166. Counted again with the first 24 alone, it brings 1.1 (60.5 %).
Any figure of the reader given before this line is void.

**Result, 30 December: not kept.** Taught again on what the trees put first (four epochs, then two; functions taken by chance as wrong ones), five folds of whole repositories:

| | first | first 3 | right by the commit, told for 15 % of the pairs | for 20 % |
|---|---|---|---|---|
| trees | 43.1 % | 58.5 % | 81 % | 77 % |
| trees and reader, four epochs | 44.8 % | 59.6 % | 80 % | 79 % |
| trees and reader, two epochs | 44.3 % | 59.9 % | 81 % | 79 % |

1.4 points more in the first 3, about 2 more told at 80 %: under 3 on both. The trees go alone.

## Before anything speaks by itself

The commits show only cases where a helper exists. In most functions written there is none, so what a wrong alert costs is measured elsewhere: on functions added in real histories, the ten public histories of goal 2, the half kept for development, where no later commit replaced the lines.
The search asks at each commit what it would say of the functions added or changed. Readers who do not know what the commit did say of each alert: `call` (the function named does what these lines do, they should call it), `near` (it would need to be changed first), `no`.
- **At most 2 in 10 of what it says is wrong** (goal 2), `near` counted as wrong. What the graph of commits proves right is not taken from the sample.
- **At most 1 commit in 10 is interrupted for nothing** (goal 13): the alerts of today and these together.
- `suggest`, `find_existing_code` and `check --list` answer a question: there the order is what counts, and the bar on wrong alerts is not theirs. The hook's refusal, `check` and the end of a turn speak by themselves: both bars hold for them.
The level from which it speaks is chosen on the open pairs and that half, and frozen before the closed pairs are opened.

**How the level is chosen**, written on 31 December before any answer. The search was asked at up to 250 commits of nine of the ten histories (the tenth had not come back): 11,602 functions added or changed in 1,774 commits. It names a function
with a chance of .5 or more for 109 of them, in 67 commits; `check` speaks today in 81. Each function and helper counts once. Read, blind and mixed: 153 of these answers at four levels of the chance (.3 to .4: 25, to .5: 40, to .6: 38, above: 50),
60 of functions taken by chance in the open repositories (1 a repository, .4 and more), and 60 open pairs as the commits made them, which say how often the commits themselves are right.
- It speaks from a chance L of {.4, .5, .55, .6, .7}, when the lines are m or more of {2, 3, 4, 5}, never when the two names say opposite operations (`get`, `set`), when one file is made from the other, or when the function cannot be called by its name.
- Taken: the pair (L, m) that speaks most often among those for which 80 % or more are `call`, by the mean of two readers, each level weighing what it weighs among all the answers. None reaches it: nothing speaks by itself.
- This choice is made on what it is then measured on. So the bar of goal 2 is counted **once more, after the freeze, on the other ten histories** (`confirm` in `histories.json`), 60 answers or all there are, with the interruptions of `check` and these together.

## A call, or nearly: read from the two codes

Written on 31 December, after the first reader's 273 answers and before any count of what follows. By her count nothing may speak by itself: of what the search says in histories, 18 are `call`, 85 `near`, 50 `no`, and a higher chance does not
bring more `call`. The search measures likeness; `call` asks that nothing is left over. So the lines and the function are laid one on the other, statement by statement in their order, a parameter of the function standing for any expression, one of its own names for one name:

- *left there*: statements of the function without a counterpart, and among them those that act (a call, a throw, something changed that is not its own);
- *left here*: the same for the marked lines;
- *otherwise*: places where both are the same but for a name, a member, a function called or a constant that is no parameter: the function would have to be changed first;
- *torn*: one parameter that would have to be two values at once, one name that would be two;
- *given*: the lines leave two names or more, or one where the function gives nothing back;
- *not from there*: private to another file, or a method of an object of another class.

Two ways to use them, both tried on the open pairs:
- **T**: ten more numbers for the trees, taught again on the same commits, five folds of whole repositories;
- **S**: the trees as they are, and silence unless: nothing that acts is left there; at most one statement is left here; nothing is otherwise, torn, or not from there; what is given fits.

The level of the chance is chosen from the commits alone, for each way: the lowest at which at most 1 in 200 functions taken by chance is told something. This takes the place of the choice of (L, m) above: no limit that ships comes from a model's answers, readers only measure.
**Kept to speak by itself** if, of the answers already read in histories and by chance (213, the pairs aside) that pass, at least 12 pass and 80 % or more are `call` by the mean of the two readers. Then frozen, and counted once more on the `confirm` histories as said above.
Otherwise nothing speaks by itself; the ten numbers stay in the trees only if they bring 1 point or more in the first 3 over the five folds, or 2 points right by the commit at 15 % told.

**Made exact on 31 December, after a first look at the 153 answers of histories only, before the open pairs or the level**: the code was found wrong on some, and the words above are now read so. A value given back that has no counterpart counts as something that acts, but for the nothing of a guard. A name declared of
another type is *otherwise*. A name counts as given only when a statement laid on the function makes it, and it is read in its own block. *Not from there* holds too for a script that cannot be imported, and, as already said, when one file is made from the other: most of the names of the shorter one are in the longer one.
These answers have thus served to write the measure: what they say of it is no proof. Only the count on the `confirm` histories is.

**Result, 31 December, on the open pairs (5,169 pairs, 4,960 functions taken by chance; five folds of whole repositories; `fits.py`)**

| | first | first 3 | right by the commit, told for 15 % of the pairs | functions by chance told at that level |
|---|---|---|---|---|
| trees as they were | 43.1 % | 58.5 % (57 to 60) | 81 % | 2.2 % |
| T, ten numbers more | 45.7 % | 60.5 % (59 to 62) | 85 % | 1.6 % |

The ten numbers stay: 2 points in the first 3, 4 points right at 15 % told.
At the level where 1 function by chance in 200 is told something:

| | level | pairs told | right by the commit | read answers that pass | `call` |
|---|---|---|---|---|---|
| S | .356 | 7.8 % | 88.4 % | 16 | 81 % |
| T | .742 | 8.1 % | 88.5 % | 16 | 51 % |
| T with the conditions of S | .596 | 7.5 % | 87.9 % | 15 | 86 % |

`call` is the mean of the two readers; where the second did not read, he is taken from what he said of the 93 that both read. The third row was not announced as a way of its own: it is both together, and it is the one kept since the numbers of T stay in the trees anyway.
Two things to say beside it. Nine of the thirteen `call` come from the histories that served to correct the measure; of the six by chance that pass S, four are `call`. And it tells 7.5 % of the pairs, not 15: **as an answer to who asks, the 15 % of bar 2 is counted at the level that tells 15 %; what speaks by itself is told apart, with its own share.**
Frozen so, then counted on the `confirm` histories: 60 answers or all there are.

## How the closed part is counted

Written on 31 December, before it is opened, with the program frozen at `587b929b`. `few.rs` alone changes after it, to write down what the built-in trees say.

- **What the bars judge** is what ships: the trees with the ten numbers, and for what speaks by itself the conditions too. That version was added after the rule, as a third row; the trees as they were and S are told beside it, from the open part.
- **Bar 1**: the function the commit calls, or one of the same body, in the first 3; a commit counts once; interval by repository. **Bar 3**: the same count for the plain search, 5 points under or more.
- **Bar 2**, at the level that tells 15 % of the pairs: the closed pairs in the order of the chance of their first answer, the first 15 %. Of these, one a repository, the one of the smallest sha256("judge:" + id); the repositories by sha256("judge:" + owner/name), the first 100, or all there are.
  The question is the one the readers had, word for word. **Right is `call`**, by the mean of two readers, the second on 30 of them (the first 30 in that order). `near` is told beside, and is not right.
  Known before: of 60 open pairs as the commits made them, the first reader calls 23 `call`, 18 `near`, 19 `no`: a share of what commits do is not a call for her.
- **What speaks by itself** has its own share, never told as bar 2: the closed pairs for which it would speak, how many, right by the commit; its verdict is the `confirm` count alone. At most 2 in 10 not `call`, and fewer than 1 commit in 10 with an alert judged false, those of `check` included. Under 20 answers there is no verdict, and it stays silent.
- Told beside: by language, and by size of repository (functions: under 500, to 2,000, to 10,000, above), with counts; nothing is concluded from a group under 30.
- Opened once. Nothing learnt there goes back in the program.

**The closed part, opened once on 31 December** (`closed.py`; program `587b929b`): 2,922 pairs of 655 repositories, 2,910 answered (12 of a repository that stopped; 42 whose helper or file was not read count as missed), 2,715 commits.

| | found | bar | |
|---|---|---|---|
| 1. true helper in the first 3 | **58.7 %** (57 to 61) | 50 | held |
| 3. more than the plain search | **+14.8** (13 to 16); plain 43.9 % | 5 | held |
| 2. right when told for 15 % of the pairs | read by judges, below | 80 | open |

First 43.8 % (plain 29.9), first 10 72.1 %. Told for 15 % of the pairs (436, in 15.6 % of the commits): right by the commit 80.5 %. The level that told 15 % of the open pairs is not used: the order is.
What would speak by itself, apart: 178 pairs, 6.1 %, right by the commit 85.4 %.
Seconds for a function: 0.02 for half of them, 0.16 for 95 %, 0.97 at most.

| language | pairs | first 3 | plain | | repository | pairs | first 3 | plain |
|---|---|---|---|---|---|---|---|---|
| Rust | 456 | 64 % | 49 % | | under 500 functions | 181 | 66 % | 55 % |
| TypeScript | 393 | 62 % | 45 % | | to 2,000 | 428 | 63 % | 50 % |
| Go | 341 | 65 % | 47 % | | to 10,000 | 1,082 | 59 % | 44 % |
| Java | 288 | 65 % | 52 % | | above | 1,177 | 57 % | 41 % |
| C | 239 | 47 % | 40 % | | | | | |
| JavaScript | 238 | 52 % | 36 % | | | | | |
| Python | 236 | 59 % | 45 % | | | | | |
| C# | 181 | 66 % | 44 % | | | | | |
| C++ | 168 | 43 % | 31 % | | | | | |
| Swift | 111 | 61 % | 49 % | | | | | |
| Kotlin | 96 | 54 % | 48 % | | | | | |
| TSX | 60 | 64 % | 42 % | | | | | |
| PHP | 36 | 61 % | 42 % | | | | | |

C and C++ are under 50 %. Ruby has 25 pairs: nothing is concluded.
**The ten `confirm` histories**: 1,701 commits, 44,983 functions added or changed, 63 answers would be given, 52 once each, a helper written by the same commit aside, as in all that was read before. All 52 are read, mixed with the 100 closed ones, in the same sheets.

**The verdicts, 31 December** (`lastscore.py`; the first reader read all 152, the second none of them: he is estimated from the 93 answers both gave before)

| | right | bar | |
|---|---|---|---|
| 2. told for 15 % of the closed pairs, 100 answers | **62.1 %** (54 to 70); the first reader alone 66 `call`, 22 `near`, 12 `no` | 80 | **not held** |
| speaking by itself, `confirm` histories, 52 answers | **44.6 %** (23 to 57); the first reader alone 24 `call`, 16 `near`, 12 `no` | 80 | **not held** |
| commits with an alert judged false | 26 of 1,701, 1.5 % | 10 % | under it, but both were needed |

- If the second reader said `call` 60 times of 60, bar 2 would come to about 76 % and the other to about 63 %: neither verdict can change.
- When the answer is what the commit did (79 of the 100), the first reader says `call` for 59, 75 %; when it is not, for 7 of 21.
- One history gives 25 of the 52 answers, 14 of them `call`. Without it: 10 of 27.
- The 86 % found on the answers read before did not hold on new histories: some of them had served to correct the measure.

**So nothing speaks by itself.** What would have is taken out of the program (it is in `8ea17e56`). The search answers who asks: `sci find --code`, `find_existing_implementation`, `check --list`, in words that say *may*.
