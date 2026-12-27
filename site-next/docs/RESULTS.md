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

## 8. Real agents

**Installing sci had no proven effect on what agents reuse.** They did the same tasks with and without it; we counted how often they reused the function that the author of the project had used, or another one that does the same.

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

- **Making agents reuse more.** See above: no proven effect. The target was 98 %, without the agent calling sci. With sci, Codex is at 98 % ({n:live.sci}), but it called sci itself each time, and it is at 90 % without it.
- **Slow code.** Three rounds of alerts on projects never seen: a reader would have acted on 1 of 30, 3 of 17, then 4 of 18. The target was one in two. On the projects of the last round, the published version gives 12 alerts and keeps those 4; its filter was chosen on these very alerts, so that is no rate for other code. `sci slow` stays for who asks, and nothing is announced by default.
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

**Agents that reuse 98 % of the time**: one sentence in `AGENTS.md`, a list with the request, a note, **a refusal of the write with the code of the original**, then all that `sci init` installs. None had a proven effect (section 8).

**Slow code, five useful alerts in ten**: three rounds, the last two after new filters, with **alerts only where a correction was run and timed**: 1 of 30, 3 of 17, 4 of 18.

**C++ and Ruby, the weakest languages of the contract while building**: the official declarations read by the same reader as the repository; type engines made by others, which know fewer targets than ours in Python (78 % against 87 %) and were kept as judges; **writing the missing signatures by reading the packages that have none**, which took Ruby from 5 % to 88 % of known targets.
