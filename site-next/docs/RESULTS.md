# Results of version {n:version}

What was measured, on what, by which script, and what failed. Scripts are in [`bench/v4`](../bench/v4) and `crates/*/examples`.

**Repositories.** [`bench/v4/corpus.json`](../bench/v4/corpus.json) pins public repositories by commit, ten per language, in two groups: some were read while building, the others only to measure. Third-party code is never run outside a machine without network.

**Judges.** Readers were AI models which did not know the tool behind an answer. Their readings measure; none was used to train.

1. [Finding a function written again](#1-finding-a-function-written-again)
2. [What an announced chance is worth](#2-what-an-announced-chance-is-worth)
3. [Knowing where a call goes](#3-knowing-where-a-call-goes)
4. [The duplicates of a repository](#4-the-duplicates-of-a-repository)
5. [Libraries](#5-libraries)
6. [Size and speed](#6-size-and-speed)
7. [Corrections](#7-corrections)
8. [Real agents](#8-real-agents)
9. [What failed](#9-what-failed)
10. [What was tried where a target was missed](#10-what-was-tried-where-a-target-was-missed)
11. [Repositories kept sealed until the end](#11-repositories-kept-sealed-until-the-end)

## 1. Finding a function written again

A model reads a description of a function, never its code, and writes the function. The question: where does the tool put the original?

**On repositories nobody had looked at.** Nineteen repositories in ten languages, 150 to 299 stars, outside every list of ours. The descriptions and the rewrites are by Claude Sonnet; nothing in sci was tuned on them. {n:new.n} rewrites, half from a detailed description and half from one sentence.

| Tool | Given the draft: first | in the first five | Given the description: first | in the first five |
|---|---|---|---|---|
| **sci** | **{n:new.first.sci}** | **{n:new.five.sci}** | **{n:new.words.first.sci}** | **{n:new.words.five.sci}** |
| semble 0.9.2 | {n:new.first.semble} | {n:new.five.semble} | {n:new.words.first.semble} | {n:new.words.five.semble} |
| codebase-memory | {n:new.first.cbm} | {n:new.five.cbm} | {n:new.words.first.cbm} | {n:new.words.five.cbm} |

jscpd takes a minute of processor for each question, so it was asked on 11 of these repositories, the smaller of each language and both for Python. Draft given, {n:near.n} rewrites:

| Tool | first | in the first five |
|---|---|---|
| **sci** | **{n:near.first.sci}** | **{n:near.five.sci}** |
| jscpd 5.4.4, loosest settings | {n:near.first.jscpd} | {n:near.five.jscpd} |
| semble 0.9.2 | {n:near.first.semble} | {n:near.five.semble} |
| codebase-memory | {n:near.first.cbm} | {n:near.five.cbm} |

jscpd is the closest rival. sci is ahead of it by 15 points in first place (range 8 to 23) and 16 in the first five (10 to 23). It does not answer a sentence.

In the first five, sci is ahead of semble by 16 points with the draft (range 9 to 22) and 27 with the description (20 to 34). These repositories are small, 3,000 to 12,000 lines, which is easier for every tool. A twentieth repository was drawn and withdrawn afterwards because of its nature.

**On the questions sci was tuned on.** Larger repositories, 683 rewrites by DeepSeek V4.1 Flash. sci's search was adjusted on these questions and the other tools never saw them, so this table favours sci. Original in the first five:

| Tool | Draft from a detailed description | Draft from one sentence | The detailed description itself | The sentence itself |
|---|---|---|---|---|
| **sci** | **{n:find.long.sci} / {n:find.long.n}** | **{n:find.short.sci} / {n:find.short.n}** | **{n:find.words.long.sci}** | **{n:find.words.short.sci}** |
| semble 0.9.2 | {n:find.long.semble} | {n:find.short.semble} | {n:find.words.long.semble} | {n:find.words.short.semble} |
| jscpd 5.4.4, `--mcp`, loosest settings | {n:find.long.jscpd} | {n:find.short.jscpd} | does not read words | |

On the 700 rewrites of the same set, CodeRankEmbed (137 M weights, on a GPU) finds 323 and 302 from a draft, 330 and 318 from words. sci, with a table of {n:meaning.size}, finds 331 and 307, then 327 and 304: ahead on code, behind on words.

Scripts: `bench/v4/rivals/unseen.py`, `bench/v4/rivals/rewrites.py`, `bench/v4/search.py`.

## 2. What an announced chance is worth

Two small models give the chances, both made of decision trees over numbers read from the common tree, both the same for ten languages.

**Are these copies worth merging?** Repositories held out of the training. Average precision: {n:pair.rules} for the rules alone (shown equal by running them, then renamed copies, then the share of common pieces), {n:pair.model} for the model, on 14,218 pairs; better in each of the ten languages ([`pair.txt`](../bench/v4/results/pair.txt)). A language left out of the training entirely: {n:pair.unseen}.

**Is this the same job in other words?** 695 rewrites never learnt from. Average precision {n:again.now}, {n:again.before} before this model. This one orders the answers and decides when a write is refused: it is made for a question where one case in two has an answer, so its number is not shown as a chance.

**Is this alert worth acting on?** Two more models turn these first answers into the chance that is printed. They learnt from real commits: functions that people added, and what sci told about them. Readers then said if the existing function was worth calling or sharing.

**What the printed chance is worth.** Read last, on 100 repositories kept closed until then, pairs that no model had learnt from. Two language models voted on each, and a stricter reader read thirty of each group before seeing the votes:

| Announced | Pairs | Worth acting on, average of the two votes (95 % range) | The stricter reader |
|---|---|---|---|
| `check`, 45 % on average | 70 | {n:told.45} (37–55) | 13 % (3–29) |
| `check`, 57 % | 70 | {n:told.55} (43–65) | 20 % (7–36) |
| `check`, 71 % | 15 | 67 % (39–88) | |
| `find --code`, 31 % | 70 | 35 % (26–45) | 10 % (0–21) |
| `find --code`, 44 % | 32 | 47 % (28–63) | 23 % (6–40) |
| `find --code`, 61 % | 37 | 64 % (48–87) | 40 % (11–69) |
| `find --code`, 75 % | 38 | 74 % (58–88) | |

Every group agrees with the votes. The rows at 71 % and 75 % hold pairs of an earlier reading too, for want of enough new ones, and the closed repositories have now served four times: a next reading needs others. The published program gives the same chance to all 580 pairs voted on. The number says what two models would answer, not what a strict reviewer would: that reader keeps far fewer. sci is seldom sure: of 1,991 alerts of `check`, 15 were announced above 0.7. The target, right nine times in ten when it says 90 %, was not reached, because it never says 90 %.

**A model that reads both functions.** `check` and `find --code` end with one more step: a small network (7 layers, 8.2 MB, inside the program) reads the new function and the existing one side by side, and its opinion is averaged with that of the trees. On 4,820 pairs of 99 repositories, each judged by a network that never saw its repository:

| | Average precision | Pairs announced above 0.7 | Of these, worth acting on |
|---|---|---|---|
| Trees, as shipped before | 0.500 | 38 | 49 % |
| Trees and the reader | 0.593 | 72 | 81 % |

Against the best trees we could fit on these pairs (0.528), the gain is +0.065 (+0.037 to +0.087). Three trainings of the same recipe give +0.065, +0.064 and +0.045; the first is the one inside. What is right here is the average of two votes by language models, on repositories used to build sci. On the closed ones, where its opinion changed the chance, the number came closer to the votes: squared error 0.167 instead of 0.199 for `check` (52 pairs), 0.174 instead of 0.234 for `find` (133).

**Better than rules, in each language.** The same 4,820 pairs, average precision. The rules alone put renamed copies first, then sort by the share of common pieces:

| | All | C | C++ | C# | Go | JavaScript | PHP | Python | Ruby | Rust | TypeScript |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Rules alone | 0.242 | 0.319 | 0.261 | 0.243 | 0.265 | 0.108 | 0.350 | 0.288 | 0.169 | 0.263 | 0.259 |
| What sci tells | 0.593 | 0.500 | 0.628 | 0.606 | 0.638 | 0.430 | 0.744 | 0.599 | 0.426 | 0.633 | 0.597 |

The range of the difference stays above zero in all ten; it is lowest for Ruby (+0.079 to +0.426) and JavaScript (+0.099 to +0.485).

Its limits:

- On the 589 pairs drawn as `check` prints them, 22 are announced above 0.7 and 61 % of these are worth acting on: still too few, and the number is too high there.
- It is no help for a function written again in other words. Alone, it silenced most of them; where the trees recognise such a case, they are believed and it is not asked. 67 % of the originals are announced, 69 % before.
- Against the best trees, C, Go, Python and Rust gain. For C++, C#, PHP, Ruby and TypeScript the figure is higher but the range crosses zero. JavaScript may lose (-0.031, from -0.124 to +0.185, 279 pairs).
- It reads 512 word pieces of a pair, about 1,800 characters: the end of long functions is not seen.
- It is not asked for a change of more than 60 functions, nor by the hook. In a change of 60 functions, about one in five holds more than the second of work it is given: the likeliest pairs are read, the others keep the chance of the trees.

**Do these two functions give the same results?** Both sides are run in an interpreter inside sci, on generated situations. On 100 repositories kept closed until then, of the 7,250 groups of copies announced at 0.50 or more:

| | Groups | Share |
|---|---|---|
| Same results in every situation tried | 1,674 | 23 % |
| The same once one or more values become parameters | 1,426 | 20 % |
| Shown different, with the input that tells them apart | 2,030 | 28 % |
| The same code once names are set aside, not run | 416 | 6 % |
| Not run, or nothing to conclude | 1,704 | 24 % |

So for 43 % the run says that one function can replace the others, as it is or with a parameter; the target was half. From 0.25, it is 37 %.

**Is "same results" right?** When the texts are the same, there is little to doubt. All 191 pairs whose texts differ were read. Three are wrong with no warning: in C#, a parameter passed by value against `in`; in PHP, an array against an object, and `===` against `==`. For three more, sci should have named a condition. Before the last correction there were 13 wrong, 9 of them because `assert!` and `debug_assert!` were taken for one thing in Rust. The corrections came after these readings, so 3 in 191 is not an error rate for other code. "Same results" is evidence: read before you merge.

Scripts: `bench/v4/train_pair.py`, `bench/v4/train_rewrite.py`, `bench/v4/train_chance.py`, `bench/v4/asked.py`, `bench/v4/announced.py`, `bench/v4/jury.py`, `bench/v4/reader.py`, `bench/v4/both/`.

## 3. Knowing where a call goes

Share of all calls of twenty repositories per language, half of them never opened while sci was built, those to standard and installed libraries included, whose exact target is known.

| C | PHP | Go | Rust | C# | C++ | TypeScript | Python | Ruby | JavaScript |
|---|---|---|---|---|---|---|---|---|---|
| {n:calls.c} | {n:calls.php} | {n:calls.go} | {n:calls.rust} | {n:calls.csharp} | {n:calls.cpp} | {n:calls.typescript} | {n:calls.python} | {n:calls.ruby} | {n:calls.javascript} |

TypeScript counts the `.ts` and `.tsx` files. With the JavaScript files of the first ten repositories, most of them in one project, the share is {n:calls.typescript.all}.

Every point measured on the ten languages, from files that crash the reader to the commands of the product: [`contract.md`](../bench/v4/results/contract.md).

**What the closed repositories showed.** Version 4.0.0 had no crash on the hundred repositories that could be read while building. On the hundred others, `callers` never answered in three (one crash in TypeScript, two endless loops, in Rust and in Ruby), and of 47,123 files damaged on purpose, 3 crashed the reader and 3 gave no answer within a minute. Version 4.0.1 repairs the three repositories and the three crashes. The three slow files, JavaScript of 1.5 MB, still take 98 to 254 s when they are read directly; `sci` skips them, as generated or too large. Nothing else changes: on the 197 other repositories, 2.5 million calls, four answers really changed, all in one Ruby repository where two aliases stand for each other. The other commands, 741 writes sent to the hook and the 31 Codex tasks got the same answers, so the figures measured on 4.0.0 hold for 4.0.1. The table counts the three repaired repositories, which is why TypeScript and Rust are a little lower than they were without them.

Version 3 knew 12.4 % of them in Python and read no type in the other languages.

Are the targets right? Compared with the Go, Rust, TypeScript, C# and PHP compilers or analysers, and with Python and Ruby programs traced while their tests ran: 99 to 100 % agree, wherever the reference has an answer.

Scripts: `crates/sci-resolve/examples/resolve_bench.rs`, `bench/v4/oracle_*`, `bench/v4/trace_python.py`, `bench/v4/ruby_trace.rb`.

## 4. The duplicates of a repository

The same nineteen repositories nobody had looked at. At most four reported families of each, drawn at random, read without knowing which tool reported them. The question: should these copies be merged?

| Tool | Reported | Read | Useful (95 % range) | False | Useful in all, estimate | Useful finds of the other tools, also held |
|---|---|---|---|---|---|---|
| **sci** | {n:dup.told.sci} | 69 | **{n:dup.sci}** (39–68) | 1 | **{n:dup.found.sci}** | 37 of 60 |
| codebase-memory | {n:dup.told.cbm} | 55 | {n:dup.cbm} (39–76) | 1 | {n:dup.found.cbm} | 12 of 65 |
| PMD CPD | {n:dup.told.pmd} | 74 | {n:dup.pmd} (34–58) | 1 | {n:dup.found.pmd} | 26 of 63 |
| jscpd, set to find everything | {n:dup.told.jscpd} | 76 | {n:dup.jscpd} (7–20) | 22 | {n:dup.found.jscpd} | 73 of 87 |

sci is level with codebase-memory on the useful share and finds more of them; it is not surely ahead of PMD, whose range overlaps.

**What to know about the first row.** an earlier sci told everything above a chance of 0.25, and 35 % was useful (21–50). It now tells what is above 0.50, "more likely than not": a new draw was read for this row. The cost is real: at 0.25 it held 57 of the 66 finds of the others. `sci duplicates` counts what is under the bar, and `--all` shows it.

| Chance announced | Read | Worth merging |
|---|---|---|
| 0.85 or more | 20 | 85 % |
| 0.70 to 0.85 | 46 | 74 % |
| 0.50 to 0.70 | 57 | 44 % |
| 0.25 to 0.50, earlier version | 45 | 18 % |

A second reading of 120 pairs gave the same answer 112 times.

An earlier round on thirty repositories, with every tool and setting tried, is in [`bench/v4/rivals`](../bench/v4/rivals).

## 5. Libraries

The standard libraries of the ten languages are described inside the program. Share of the calls to them, in the same twenty repositories per language, that fall on a function it describes; the target was 80 %:

| Go | Python | PHP | JavaScript | Ruby | TypeScript | Rust | C# | C | C++ |
|---|---|---|---|---|---|---|---|---|---|
| {n:std.go} | {n:std.python} | {n:std.php} | {n:std.javascript} | {n:std.ruby} | {n:std.typescript} | {n:std.rust} | {n:std.csharp} | **{n:std.c}** | **{n:std.cpp}** |

C and C++ are under the target. In C it is mostly `assert`: 6,504 of the 8,189 calls left out; the ten repositories read while building gave 82 %, which is why it was not seen before. In C++, constructors, `begin`, `end`, `size`, `push_back` and `c_str` are left out on purpose, because no agent needs to be told they exist.

Of 2,134 popular packages, {n:libs.packages} can be read when they are installed.

Asked in words for a job that a library does, sci puts the right function in its first five answers {n:libs.top5} of the time, 61 % before this version's network. The target was 80 %. These are 2,573 questions of Stack Overflow, about standard libraries, that nothing had learnt from; the range is 75 to 78 %. Where the question has two answers that name the same function (338), it is 91 %.

| JavaScript | PHP | C++ | C | C# | Python | Ruby | Go | Rust |
|---|---|---|---|---|---|---|---|---|
| 87 % | 82 % | 81 % | 81 % | 78 % | 78 % | 70 % | 68 % | 62 % |

TypeScript has 7 questions only, all answered.

- On libraries it never learnt from, 62 % instead of 56 % (436 questions).
- The questions stop in June 2023: a function younger than that is found by its words only. So are those of the packages you install.
- The model it was made from may have read Stack Overflow before us.

Scripts: `crates/sci-libs/examples/eval.rs`, `bench/v4/libs/near`.

## 6. Size and speed

A machine of GitHub Actions with four cores that does nothing else. The ten languages mixed in equal parts; the first index includes the first reading of the standard libraries.

| | 100,000 lines | 1 million | 4 million |
|---|---|---|---|
| First index | 4.3 s, 94 MB | 8.3 s, 236 MB | 32 s, 538 MB |
| One file changed | 0.07 s | 0.15 s | 0.39 s |
| Answer at a request, 95 % of cases | 0.14 s | 0.31 s | 0.87 s |
| Answer before a write, half of cases | 0.05 s | 0.26 s | 0.90 s |
| Answer before a write, 95 % of cases | 0.17 s | 0.75 s | 3.5 s |
| Who calls this? | 2.7 s, 436 MB | 12 s, 981 MB | 28 s, 2.4 GB |
| Whole duplicate report | 0.5 s | 3.5 s | 12 s |

The same measure on the build of the day before, on another machine of the same kind, gave 4.2, 9.5 and 41 s for the first index; version 4.0.1, on a third one, 3.0, 5.8 and 22 s. What is measured here did not change between these versions, so the difference is the machine. The table is version 4.0.0.

**Version 5 does more, and is slower where it does.** Four projects written with agents, the published 4.0.1 and version 5 in turn on one machine, twice each; the two runs agree but on the smallest project, where times under half a second move.

| | 4.0.1 | 5 |
|---|---|---|
| First index | 0.3 to 4.8 s | 0.4 to 6.0 s |
| First duplicate report | 0.4 to 2.4 s | 1.0 to 8.5 s |
| The same report again | 0.4 to 2.4 s | 0.2 to 1.9 s |
| `sci find`, from words | 0.05 to 0.20 s | 0.12 to 0.46 s |
| `sci check` | 0.06 to 0.54 s | 0.36 to 3.5 s |

One single Rust project of 456,000 lines is the heaviest case for "who calls this?": 2 GB.

Killed twenty-five times in the middle of its first index at one million lines, it gave the same answers afterwards every time, and lost under two seconds of work. Version 4.0.1 was put through it again, with the same result.

Against the other tools: one draft asked about in 100,000 lines of Python, in seconds of processor, the program started again each time.

| | First question | Same question again | After a file has changed |
|---|---|---|---|
| **sci** | 6.0 | **0.3** | **0.6** |
| dupehound | 4.7 | 5.1 | 5.1 |
| jscpd | 9.1 | 9.0 | 9.0 |
| semble | 26.5 | 8.8 | 9.1 |
| PMD CPD | 21.0 | 18.8 | 17.3 |
| codebase-memory | 49.9 | 7.4 | 52.7 |

A whole duplicate report on ten repositories, one a language, 137,820 lines: dupehound 8 s, jscpd 15 s, **sci 21 s**, fossil 35 s, PMD 154 s, codebase-memory 166 s.

Scripts: `bench/v4/scale.py`, `bench/v4/robust.py`, `bench/v4/rivals/before.py`, `bench/v4/rivals/cost.py`.

## 7. Corrections

`sci fix --apply --all` on repositories it had never seen, with the code of `sci fix` frozen before each round. Each correction is applied alone, then the tests of the project run. A correction counts only when a test runs the lines it changes.

| Language | Round 3, 20 repositories: passed / failed | Round 4, 27 others | **Round 5, version 4 as published, 30 others** | not covered |
|---|---|---|---|---|
| Python | 10 / 2 | 37 / 0 | 31 / 2 | 1 |
| Ruby | 39 / 0 | 32 / 0 | 19 / 2 | 0 |
| Go | not measured | 25 / 1 | 20 / 0 | 3 |
| C# | 8 / 7 | 24 / 3 | 16 / 0 | 3 |
| JavaScript | 49 / 2 | 21 / 0 | 38 / 0 | 10 |
| TypeScript | 6 / 0 | 18 / 0 | 20 / 0 | 3 |
| PHP | 16 / 1 | 14 / 1 | 28 / 3 | 3 |
| C++ | 7 / 54 | 12 / 9 | 4 / 0, too few | 16 |
| C | 47 / 7 | 8 / 2 | 4 / 1 | 1 |
| Rust | 8 / 8 | 5 / 0 | 15 / 4 | 5 |
| **All** | 190 / 81 (70 %) | 196 / 16 (92 %) | **{n:fix.passed} / 12 ({n:fix.pct}, 90 to 98)** | 45 |

- **Round 5 is the figure of this version.** Its thirty repositories were drawn by lot by a judge who built nothing here. The list was frozen before the run, made once with version 4.0.0, then once with 4.0.1: the same corrections, with the same outcome for each. With the usual bar, without `--all`: 55 of 60.
- **Most of it is test code**: 181 of the 207. In the rest, 24 of 26.
- **C++ is not measured there**: the coverage marks broke two builds. Three of its 16 uncovered corrections do fail; counted as such, the total is 195 of 210. Two of them compile and are plainly wrong, because overloads were confused. In C++ `--apply` needs `--check "<your build or tests>"`.
- **Rust** is at 79 % in this round, 20 of 24 with the one before: use `--check` there too.
- **What fails**: a helper or a type not imported where it is now used (5 of 12), a variable the helper cannot see (3), and four others. Eight of the twelve stop the build or the loading of a file; four are only seen by the tests. Run your tests.
- **With all the corrections of a repository together**, 19 of 29 repositories passed their tests; on the thirtieth, sci had not finished after 400 seconds.
- **It removes little**: 0.6 % of the lines with `--all`, 0.13 % with the usual bar. We hoped for 10 %.

Scripts, rule and causes of each failure: [`bench/v4/repair`](../bench/v4/repair/README.md).

**Unused code taken out** (`sci unused --apply`). Two early trials took out what sci called unused, then built and tested each repository in a container without network. Their figures are withdrawn, for two reasons.

- **To pass is not to be right.** In 25 repositories written with agents, we read the names of 293 pieces of code taken out while build and tests stayed the same: 102 should have stayed. 70 are public functions and constants of a Rust library whose README says how to depend on it, 29 are settings of a PHP site that the program around it reads, and three are asked for by name by MkDocs, Ansible and Plasmo. It was one reading, by the AI model that had built the command.
- **The script could call a removal right that had not been made.** Asked for alone, a piece of code that only falls with another was left in place, and the tests of course passed. It happened to 2 of the 88 removals made with `--tests`; one of them, made for good, broke a test. The script now refuses to count what was not made, and `test_measure.py` holds a removal known to break.

The causes found were repaired, and two draws followed. For each, the program was frozen, then the rule and the bars were written, then the list of repositories, before any copy was made: 24 repositories written with agents and never opened here, drawn by a hash of their names, three a language at most; of each, twelve removals at most, drawn the same way. One reader, Claude Sonnet, was asked of each whether it should have stayed. "Cannot tell" counts against sci. The bar was 90 %.

| Draw | Repositories with something to take out | Removals read | Should go | Should have stayed | Cannot tell | By repository, mean |
|---|---|---|---|---|---|---|
| First: **missed** | 16 of 24 | 118 | **100 (84.7 %)** | 17 | 1 | 89.5 % |
| Second, after repairs: passed | 18 of 24 | 92 | **84 (91.3 %)** | 4 | 4 | 89.4 % |

- **A second reader.** Codex, a model of another family than the one that built sci, read the second draw without seeing these answers: **85 of 92 should go (92.4 %)**, 5 should have stayed, 2 cannot be told; 84.7 % as a mean by repository, below 90, because the mistakes sit in small repositories. The two agree on 88 of the 92. It did not read the first draw.
- **First draw.** Nine of the 18 come from one repository, whose modules stand in for GNU Radio, for scripts that its users bring. The others are asked for by SwiftUI, ComfyUI or a file of another project, called by a name given on the command line, or recommended by a comment.
- **Second draw.** Five of the 8 come from a course: code that its readers are to finish, and a value of an enumeration that data may name. Two are names that a comment keeps "importable for existing callers". One was a plain mistake: a component loaded with `require("…").default`. These causes were repaired after the reading, so the figure is that of the program before.
- The removals that only drop the word `export` were not read: 606 in the first draw, 513 of them in one repository, and 101 in the second.
- On one repository of 65,000 files, in the first draw, sci gave no answer in ten minutes. It counts among the 24, not among the 118. It now answers in a little over five minutes on a public runner.

**Do build and tests stay the same?** The same removals were made, all of them, those of `export` included, and each project built and tested without network. The bar was 97 %. Only what the build reads is counted: a page in TypeScript beside a program in Rust passes whatever is taken out of it. We had counted 41 of those as right in the first draw, and took them back.

| Draw | By the project's own tests | By its compiler or checker alone, where its tests do not run here | Not judged: files that the build does not read |
|---|---|---|---|
| First | 28 of 29, two repositories | 44 of 44, three repositories | 41 |
| Second | 128 of 128, five repositories | 15 of 15, four repositories | 17 |

- The one that broke: a function was taken out, and the helper that only it called was left behind, which that project's settings refuse. Repaired since.
- Few repositories could be judged: the others have nothing to take out, need a database, a graphics card or Windows, or are written in a language that this trial does not build.

- **With `--tests`**, which also takes out what tests alone use, and these tests: 7 of 7 in the first draw, 15 of 17 in the second. The two that broke were mistakes of sci: a function that dead code left in place still called, and one that a route reached through `module.exports = SomeClass`. Both causes were repaired after the measure. An eighteenth could not be tried: its version of Rust was not there.

**How much shorter does a project get?** Hardly. On 21 repositories written with agents whose tests pass, 910,819 lines outside of the tests, sci alone took out **0.33 % of the lines on average**, for a bar of 5 %. `sci unused` was applied first, then `--tests`, then `sci fix`, then `sci fix --all` up to three times, each kept to what the project's checker and tests accept.

| Repository | Lines outside of the tests | Unused code | With `--tests` | `fix`, then `fix --all` | In all |
|---|---|---|---|---|---|
| Reconner (Go) ¹ | 69,894 | 1,274, of which 416 in whole files | 144 | 77 | −2.14 % |
| SuperClaude_Framework (Python) | 6,659 | 39 | 0 | 19 | −0.87 % |
| flash-sinkhorn (Python) | 15,869 | 8 | 8 | 118 | −0.84 % |
| ephapax (Rust) | 24,210 | 132 | 3 | 19 | −0.64 % |
| Krawl (Python) | 29,347 | 75 | 0 | 83 | −0.54 % |
| melange (Go) | 47,967 | 48 | 15 | 135 | −0.41 % |
| sepia (Python) | 708 | 2 | 0 | 0 | −0.28 % |
| outlook-assistant (JavaScript) ¹ | 28,981 | 0 | 0 | 54 | −0.19 % |
| obsidian-inkswell-plugin (TypeScript) | 66,468 | 4 | 110 | 3 | −0.18 % |
| altegio-pro-mcp (TypeScript) | 69,847 | 0 | 16 | 99 | −0.16 % |
| void-harvest-game (JavaScript) | 24,590 | 28 | 3 | 1 added | −0.12 % |
| applemusic-mcp (Python) | 19,014 | 0 | 2 | 21 | −0.12 % |
| togomcp (Python) | 30,235 | 0 | 0 | 36 | −0.12 % |
| BloodTrail (Go) ² | 40,156 | | | | −0.11 % |
| ibx (Rust) | 99,986 | 0 | 0 | 89 | −0.09 % |
| sluis (Rust) ² | 11,634 | | | | −0.08 % |
| obscura (TypeScript) | 12,249 | 4 | 0 | 5 | −0.07 % |
| cubby (JavaScript) | 15,781 | 10 | 0 | 4 added | −0.04 % |
| sense-calibrator (JavaScript) ¹ | 31,239 | 1 | 4 | 0 | −0.02 % |
| KRouter (Python) | 35,579 | 1 | 0 | 0 | 0.00 % |
| uv-sbom (Rust) | 18,596 | 0 | 0 | 0 | 0.00 % |

¹ Stopped before the last round of `fix --all`, for want of time: what was done until then. ² Not finished in this run: the figure of an earlier program, up to `sci fix`.

- **By source**, on the 19 of this run: 1,626 lines of unused code, 416 of them in two whole files; 305 with `--tests`; 753 from duplicates written without asking for a name. 30 unused dependencies are named besides.
- **Duplicates that ask for a name** would add about 2,700 lines at most on the 21, 0.3 %, half of them in one repository. They are not in the table: no name was given here.
- **What is left is not unused code.** Commented-out code is 70 lines, copies of whole files 0.2 %. Read by hand by the AI model that built sci, samples of three of them could lose about 2 %, 7 % and 12 %: near copies with small differences, and long ways to write short things. That is the largest reserve, and sci does not reach it.
- **`fix --all` broke the checker or the tests in 13 of the 19**, before `--check` took back what they refused; in KRouter one complaint of the type checker was left even so. Use `--check`.
- **With an agent that does the work**, on the same projects but sepia: **4.97 % on average** of the code outside of the tests, for the same bar of 5 %: missed. Lines are counted after one formatter has gone over both texts, without comments or blank lines, so that form counts for nothing. Agents (Claude Sonnet 5.6, then Muse Ember 1.1) followed the lists of sci, then read the code zone by zone for what the lists do not hold. From 1.0 % (void-harvest-game) to 13.7 % (flash-sinkhorn); nine of the twenty are under 3.1 %. It took eight ways of asking, tried on these same twenty, so a project never seen may give less. Most of it comes from long ways to write short things, which the agent sees and sci does not.

Scripts: `bench/v5/trim/measure.py`, `bench/v5/trim/draw.py`, `bench/v5/trim/ask.py`, `bench/v5/trim/less.py`.

## 8. Real agents

### Version 5: on the hard cases, agents reuse more

The tasks come from the history of repositories written by agents: the commit before the one where an agent wrote again a function that was there, and the request of that time, which names neither the function nor its file. Of 54 such tasks, the 33 kept are those where Claude Sonnet alone copied at least four times in ten, in runs made only to choose them. So the figures below are about **hard cases chosen for it**, not about everyday work. 21 of the 33 come from public repositories; the others come from one that is not public.

| Agent | Tasks, runs in each arm | Reuse without sci | **With sci** | Difference, 95 % range | Input tokens | Time |
|---|---|---|---|---|---|---|
| Claude Sonnet 5.6 | 33, twice | 9 of 66 | **43 of 66** | +52 points (+42 to +66 with the first reader) | +1 % new tokens, +8 % in price | +36 s |
| Codex, gpt-6.3-astra | 12 public, once | 5 of 12 | **9 of 12** | +33 (+12 to +57) | −4.6 % | −27 s |
| Gemini Helium | 21 public, once | 1 of 21 | **11 of 21** | +48 (+29 to +65) | +15 % | +20 s |
| Muse Ember 1.1 | 21 public, twice | 2 of 42 | **20 of 42** | +43 (+28 to +61) | +16 % | +43 s |

- **The bars, written before**: 20 points more, at most 5 % more tokens and 2 s more. The four agents pass the first. Only Codex holds the cost; Claude holds it in tokens and not in time.
- **Each agent met the sci of its day**, builds made between 28 December 2026 and 1 January 2027, not the published one.
- A program sorts a change into reuse or copy from the code alone. The unclear ones were read by a model that knew neither the agent nor the arm. For Claude, two readers of two makers agreed on 33 of 37.
- In 53 of 54 copies made without sci, the agent had had the old function before its eyes. It does not copy for not knowing: a note changes little, a write refused once, with the code of the original, changes it.
- What did not help: a refusal cut to one line (18 of 33 instead of 41 of 66, before reading), and never refusing twice in a session (same reuse, same cost).
- Tests broken by the change, for Claude: no difference shown between the two arms.

**Fifty requests in a row.** Six projects taken at an old commit, then fifty real requests of their history one after the other, with sci and without.

| Writer | Functions too many left, without and with sci | Slow places | Both together |
|---|---|---|---|
| Claude Sonnet 5.6, counted by Codex | 228, **90** (−61 %) | 53, 44 | −52 % |
| the same, found by at least two readers | 161, **60** (−63 %) | 31, 32 | −52 % |
| Muse Ember 1.1, two readers | −51 to −52 % | 41, 42 | −49 % |

The bar was −60 % for both together: **missed**. sci changes nothing to the slow places that an agent leaves. A last request, "tidy up what you wrote", sent in both arms after the fifty, did not widen the gap (−29 % of copies, −37 % before it).

Scripts and protocol: [`bench/v5/tasks`](../bench/v5/tasks/PROTOCOL.md).

### Version 4: no proven effect on tasks that agents already do

They did the same tasks with and without it; we counted how often they reused the function that the author of the project had used, or another one that does the same.

| Run | Tasks | No help | One sentence in `AGENTS.md` | With sci | Difference, 95 % range |
|---|---|---|---|---|---|
| **Version 4 as published**, Codex with gpt-6.1-terra, both series | 31 hard ones, ten languages, twice | {n:live.none} | | **{n:live.sci}** | +8 points (0 to +18) |
| of which version 4.0.1 | the same 31 | 28 | | 31 | +10 (0 to +23) |
| of which version 4.0.0 | the same 31 | 28 | | 30 | +6 (0 to +16) |
| A build made before the release, three models | the same 31 | 68 of 77 | | 70 of 77 | +4 (−4 to +13) |
| of which DeepSeek V4.1 Flash | 31 | 28 | 29 | 29 | +3 (0 to +10) |
| of which MiniMax M3.1 Flash | 31 | 26 | | 28 | +6 (0 to +16) |
| of which Qwen4 35B, abliterated | 15 | 14 | | 13 | −7 (−27 to +13) |
| An earlier version, automatic messages only, two models | 18 in Python | 40 of 54 | | 47 of 54 | +13 (−2 to +28) |

- **The published version.** The range touches zero: no difference shown, by the rule written before. Everything rests on three tasks, the same in both series: always failed without sci, failed once in six trials with it. The other 28 are done every time in both cases, so the second series mostly repeats the first. Of the five wins, what sci said named the function in two at most. One of the 61 is a class that calls the function in its turn: counted the other way, it is 60 against 56, +6 points (−2 to +18).
- **What it costs.** 35 s per task instead of 28, and 22 % more tokens read. Codex called sci by itself in all 62 runs. The list given with the request held the right function in 2 runs of each series.
- **The earlier build.** We had announced +15 points for the three models; the range excludes it. Their 77 runs with sci were sent again to version 4.0.0: only 47 would get the same answers all along, so 70 of 77 is not a score of this version.
- These agents already find the function alone nearly nine times in ten, so there is little to gain.
- The request never held a word of the function's name. In that case the list of the earlier build held the right function 5 times in 77. It was reused the 5 times.
- One sentence, "look for an existing function first", did as well as sci with the one model we tried it on.
- Reuse was measured, not whether the code is right. Ten runs of the earlier build were cut at 40 minutes, none of the published version. An AI model read the unclear cases.

Scripts: `bench/v4/run_codex.py`, `bench/v4/codex_report.py`, `bench/v4/run.py`, `bench/v4/report.py`, `bench/v4/again.py`. Protocol, written before the runs: `bench/v4/PROTOCOL.md`.

## 9. What failed

- **Making every agent reuse more, at no cost.** On everyday tasks version 4 had no proven effect: with sci, Codex was at 98 % ({n:live.sci}), and at 90 % without it. On hard cases version 5 has one with four agents, but three of them take 20 to 43 s more a task, and two read 15 to 16 % more tokens.
- **Slow code.** Three rounds of alerts on projects never seen: a reader would have acted on 1 of 30, 3 of 17, then 4 of 18. The target was one in two. On the projects of the last round, the published version gives 12 alerts and keeps those 4; its filter was chosen on these very alerts, so that is no rate for other code. `sci slow` stays for who asks, and nothing is announced by default. Version 5 rebuilds it on the whole project (tables, indexes, who calls what and how often). On a Python and SQLite project used while building it, its 21 alerts touch 40 of the 51 problems that three readers had listed; on a React application that keeps its data on the device, 6 alerts touch 15 of 47. "Touch" means the same place, not always the same cause, and both projects were looked at while building: this is no rate for other code. On 104 projects it had not seen, it touches 15 of the 133 slow places that two readers had both listed (11 %), and of 95 alerts read by one reader 13 were useful, 22 minor and 60 wrong: far from the targets (60 % found, 80 % useful). Missing indexes did best, 6 useful of 13; work done again (2 of 42) and page layout (1 of 17) did worst. By default only the indexes and the loops are told now. Of 343 queries, the planner and the real SQLite agree on 339; the 19 indexes proposed that could be timed are all used by SQLite and at least ten times faster on 100,000 invented rows.
- **Slow code, what did not help an agent.** Version 5 also wrote cards: for each screen, request or timer, the work below it and its code, "to read", never "slow". An agent (Claude Sonnet 5.6, 60 tool calls) looked for slow code in nine projects, twice each, alone, with 20 cards, and with as many cards drawn at random; two judges read the 244 findings without knowing their origin, and agreed on 212. Useful causes for both judges, mean of two rounds: alone 34.0, with cards 34.0, with random cards 37.0. The rule written before asked for 1.5 times the agent alone. The cards are gone. The agent alone was right for both judges in 80 % of its findings, which no rule here comes near.
- **Slow code, nothing that makes an agent find more.** On the nine projects of the cards, 57 slow places were useful to both judges. One run of the agent alone finds 35.0 of them on average, two runs 44.5, four 52.9. A page of evidence for the agent (work done twice, waits in a row, what starts what; counts, no verdict) held 32 of the 57, and as many places drawn at random 31.8. An agent using that page perfectly would find 1.29 times what it finds alone, where the target was 1.5: the page was taken out before any trial. It had no counts from a test run in it.
- **Slow code, no gain expected from directed passes.** When a run missed one of the 57, it had read the lines to change 83 times out of 132, and never seen the file 19 times. So on small projects the misses are not a matter of where to look, and asking again already finds nearly all that is known. On the largest, 74,000 lines, six runs together read 12 % of the lines, and two runs share 58 % of what one reads. There, passes planned by sci over files that work together were compared by calculation with as many free runs, on the known places and on the lists of two full audits that nobody judged: 0.43 to 1.07 times as many finds; two free runs and then passes over what they had not opened, 0.84 to 1.20. The target was 1.3, so no trial was run. This is one project, one way of planning, and a calculation, not a measure.
- **Slow code, no order by cost.** On 23 projects where two readers had listed 156 slow places, the first 50 functions of each by estimated cost hold 34 of them; 50 drawn at random hold 39 with as many functions and 29 with as many lines. The same on the commits that made 448 repositories faster. So `sci slow` without `--run` gives no estimate and no rank. One reader called 13 of 95 places useful, so by default it only says how many there are; `--all` shows them, and `sci audit` leaves them out.
- **Slow code, a real run.** `sci slow --run` starts the tests of a Python project twice, the second time with ten times the rows of the tables that the project fills, and tells what is sent as often as there are rows. On two public projects it sees again 96 % and 92 % of what the first run sent (healthchecks, mealie), though some tests fail for expecting their own rows; it counts 36,437 and about 335,000 statements, and tells 7 and 18 places. The rule before this one, a count in a single run, had told 47 places on these two and a private project: two readers who had not built it called 28 and 31 of them useful, 15 and 12 minor, 4 and 4 wrong (60 and 66 %, for a target of 80 %). What they called wrong was mostly one row written for each element, which is the work itself, and what they called minor mostly an index on a table that stays small: both now wait behind `--all`. The list with ten times the rows was then drawn on 143 other public projects: 49 ran, 22 sent something to SQLite, 8 had something told. Of the 29 places read, 7 of them not told by default, the two readers called 10 and 8 useful, both 7. Of the 18 missing indexes, 3 and 2 were useful, two of them where one unit of use reads the whole table many times: a missing index is now told only from five such reads. A question sent for each element of a list handed in was useful 5 and 4 times of 7, so it was told by default for the next draw. That one was made on projects nobody had opened, with the rule and the bar (70 % for each reader) written before: 48 projects tried from the head of a random list, 40 places in 17 of them. **One reader called 11 useful (28 %), 25 minor, 4 wrong: missed**, so no second reader was asked. By kind: indexes 4 of 7, repeats that grow with the rows 3 of 18, questions for each element 4 of 15. The usual reason was "small": the count is true, and thirty questions too many to SQLite are not felt. No kind reached the bar, in this draw or the one before, so all of them went behind `--all`: by default `sci slow --run` says how many places it found, and that none is proven to be felt. A last rule was fixed before looking: tell only what costs a request, a screen or a repeated job 100 ms and 30 % of its time, with 20,000 rows in each table the project fills. Of 65 places, 48 could be timed: 10 were left and 5 of them were useful, for a target of 75 %: with 20,000 rows everywhere, a loop over ten projects or five accounts looks slow too.
- **The list of `sci audit`, before anybody sorts it.** Of 120 lines from 81 projects never seen, two readers called {n:audit.codex} and {n:audit.sonnet} useful and 4 wrong each, for a goal of 90 %. One of them, Claude Sonnet, had kept {n:audit.kept}: the other, Codex, called 84 of these useful ({n:audit.sorted}) and 1 wrong. Both figures are given, and an agent is asked to sort ([`FLOOR.md`](../bench/v5/audit/FLOOR.md)).
- **The library targets**: the right function in the first five answers {n:libs.top5} of the time for 80 %, and {n:std.cpp} of the standard calls of C++ and {n:std.c} of those of C described, for 80 %.
- **Proving that two functions are equal** covers few real duplicates: most real copies differ by a constant or a name, so they are truly not equal. sci says on which input they differ instead.
- **Vectors from a large model** were tried and left out: on drafts, the small table does as well.
- **The former model of copies** gave 2 % to a true rewrite, because it had only learnt copies. This is why there is a second one.

## 10. What was tried where a target was missed

Each line is one approach, measured. In bold, the one that came from an idea meant to break with the others, most often a paper or a model less than two months old.

**The right function of a library, 80 % in the first five.** On the same questions, by the best of each:

| Approach | Result | Kept |
|---|---|---|
| The declarations of each library read like the repository, ranked by trees | 61 % | replaced |
| A model of 0.6 billion weights, fine-tuned, then distilled into a network of 0.3 million | 75 %, now {n:libs.top5} | yes |
| A second model that reads the question and the function together | 29 %, against 50 % for the first at that step | no |
| **Questions people asked for a function, as extra vectors** ([arXiv 2612.04768](https://arxiv.org/abs/2612.04768)) | worse on libraries never learnt from | no |

**As good as a large model at finding a function**, right one in the first five, from a detailed draft, a short draft, a detailed request, a short request (349 or 350 of each). CodeRankEmbed: 323, 302, 330, 318.

| Approach | Result | Kept |
|---|---|---|
| Words and structure, no model | 327, 269, 304, 229 | as the base |
| **A table of word pieces without a network**, after a model published on 28 November 2026 | 329, 288, 318, 290 | replaced |
| Our own table, and a small reader of the best answers | 331, 307, 327, 304 | yes |
| Ordering the answers by the chance announced | 623 in the first five of 700, against 638 | no |

**Right nine times in ten when it says 90 %**, on closed repositories for all but the third:

| Approach | Result | Kept |
|---|---|---|
| The share seen at each level of evidence | said 90 %, right 62 % | no |
| Set again on 4,392 real pairs | said 60 %, right 17 to 23 % | no |
| **Running the unlikely candidates too** | 5 % more useful alerts, 25 % asked | in part |
| Set again with one weight per repository | said 45 %, right 39 %; said 55 %, right 43 % | replaced |
| A network that reads both functions, its opinion averaged with the trees | said 45 %, right 46 %; said 57 %, right 54 % | yes |

**Half of the duplicates shown equal by running them**, from a chance of 0.50 unless said:

| Approach | Result | Kept |
|---|---|---|
| Running functions, "equal" whenever the results agree | 51 %, but 13 of 80 pairs with other texts were wrong | no |
| **Running a copied piece as a function, its free variables as parameters** ([arXiv 2611.10545](https://arxiv.org/abs/2611.10545)) | the only way to run copied pieces | yes |
| Two different outcomes at least, and what differs must have run | 41 %, 5 of 80 wrong | yes |
| Code without a branch accepted when its value was seen to count | 43 %, 3 of 191 wrong at the end | yes |

**Agents that reuse 98 % of the time**: one sentence in `AGENTS.md`, a list with the request, a note, **a refusal of the write with the code of the original**, then all that `sci init` installs. None had a proven effect on the tasks of version 4 (section 8); on harder ones, the refusal with the code has.

**Slow code, five useful alerts in ten**: three rounds, the last two after new filters, with **alerts only where a correction was run and timed**: 1 of 30, 3 of 17, 4 of 18.

**C++ and Ruby, the weakest languages of the contract while building**: the official declarations read by the same reader as the repository; type engines made by others, which know fewer targets than ours in Python (78 % against 87 %) and were kept as judges; **writing the missing signatures by reading the packages that have none**, which took Ruby from 5 % to 88 % of known targets.

## 11. Repositories kept sealed until the end

Thirty-nine repositories, three in each of the thirteen languages, were set aside before version 5 was built and opened once, on 2 January 2027, by the finished program. The questions, the bars and the script were written before; nothing was changed after. **One bar of six is held.**

| Question | Figure | 95 % range | Bar | |
|---|---|---|---|---|
| Duplicates found by `duplicates --all`, 200 families and 200 data at most | 627 of 1,084 (58 %) | 54 to 62 | 85 % | missed |
| Duplicates told by default, worth merging | 22 of 45 (49 %) | 34 to 64 | 80 % | missed |
| Slow places found by `slow --all` | 10 of 420 (2 %) | 1 to 4 | 60 % | missed |
| Slow places told by default, useful | none is told | | 80 % | no verdict |
| Unused code called safe, right to remove | **32 of 35 (91 %)** | 74 to 100 | 90 % | held |
| First ten lines of `audit`, useful | 28 of 40 (70 %) | 52 to 85 | 90 % | missed |

- **What "found" is compared with.** One reading of each repository by Claude Sonnet, which did not always read everything and which nobody checked. So it is a share of what this one reader saw.
- **Duplicates.** None of the 45 was called wrong: the other 23 are true copies, too small to be worth a change. By default sci tells few, and holds 17 % of what the reader saw. The whole of `duplicates --list`, which an agent is to sort, holds 80 %, in 45,009 places; its first 300 lines hold 67 %.
- **Slow code.** Of 30 places of `slow --all`, 4 were useful, 20 minor and 6 wrong. `slow --list` holds 88 % of what the reader saw, in 42,544 places: that is a list for an agent, and by itself sci does not know what is slow.
- **Unused code.** 94 places are called safe to remove. All that `unused --all` tells holds 29 % of what the reader saw.
- **A second judge.** Gemini Helium read the 150 places and its answers decide. Codex read 51 of them, drawn by hash: 11 of 15 duplicates, 1 of 10 slow places, 11 of 12 unused, 11 of 14 lines of the audit. On these 51, the two agree 41 times; Codex calls 34 good and Gemini 28.
- **What was left out.** The eight repositories of more than 200,000 lines outside of the tests, by a rule written before. Among them is the one whose name, and the name of one of its files, had been seen during the work by a search made too wide. On the 31 others no command failed, and none took more than 1 GB.
