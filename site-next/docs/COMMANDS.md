# The commands, and what each was measured at

Each command, what it does, and how often it was right. Bars that were missed are told with those that were held. [Back to the README](../README.md) · [Full results](RESULTS.md)

## `sci init [claude|codex|cursor|opencode|antigravity|muse]…`

Connect the agents of this project; `--dry-run` shows what would be written. `sci init --remove [agent…]` takes out what it put in, for these agents or for all, and leaves your own lines and what an agent that stays still needs.

What it tells them, in a few lines: search before writing, `sci check` after the edits, `sci check --list` before the end, and then look for what is slow in the functions just touched. That last sentence needs no tool and was tried alone: 24 real changes that had each brought a slow place two judges had confirmed, 27 places. An agent asked to look at its own change repaired 17 of them (63 %), and 98 of its 100 changes did exactly what the code did before; with the list of `sci slow --list` under its eyes it repaired 18. So the sentence is given to all, and the list is pushed on nobody.

## `sci find split a list into chunks`

Functions of the project, then of its libraries (those at 20 % or more), that do what these words say. When none surely does, the first line says so, and names the closest by their words, three at most: open them before you believe them. What was left out of the search (other people's code, files written by a tool, languages it does not read) is counted on one line.

## `sci find --code draft.ts --path src/new.ts`

The same, from a draft. Its closest functions are run beside it, in an interpreter of ours: one that gave the same results in every situation is said so and comes first, one that gave others in most of them is never told as a function to call as it is. A draft that is a file of the project is no answer to itself.

## `sci check [--base main]`

What your changes repeat, with the correction when it can be written; exit code 1 if something is worth a look, 0 when all it found is short. The hook and `guard` judge the same code by the same rule. A function written otherwise is told as well when it gave the same results as an existing one in all of the 40 situations or more that were tried: on 760 real commits that added one alert to the hook, two to `check` and one to `guard`, all right. The programs of the languages have five seconds in all to say whether a file is broken; the files left after that are counted.

It begins with the names your change left without an owner: a function, class, import, static method or C macro that was moved or removed while some file still uses it, with where it was and, when exactly one file declares it now, where it is. In Python, JavaScript and TypeScript it also names what the new lines import from a file of the project that never writes that name; in Python, what they use and nothing declares. Exit code 1, at most 20 places told and the rest counted; `names` in JSON. `sci guard` says it too, and the hook says it once, at the end of a turn. On 2,178 real commits it spoke once, rightly: a tool still imported a backend that the commit removed. Functions renamed on purpose in 109 public projects: it named 303 of 337 when the use was in the same file, 205 of 254 when it was in another. C, C++ and, across files, Go and Rust are the weak ones; where a name could come from elsewhere (a star import, an `include`, an `eval`, a local of the same name outside those three languages), it says nothing.

## `sci check --list [--base main]`

For an agent about to end a change, `check_diff` with `list` over MCP: what touches the lines it wrote and may be written elsewhere too, parts of long functions, constants and pages included, and the functions there that a new one may have to call. 18 lines at most, not judged: the agent opens the two places of each and keeps what is worth it. Of 29 pieces of code that a person asked to write once, in reviews of pull requests that had not been looked at, it names the two places of 11 (38 %, a bar of 50 % was missed), where `sci check` names 3; it holds copies well (12 of 17 others) and misses helpers rewritten in a few lines. 13 lines a change on average. Under 2 seconds in 77 of 92 changes of projects under 12,000 functions, 5 to 30 above.

## `sci guard [--base main]`

A warning before a commit: what it repeats, three things at most. On 400 real commits it spoke at one in ten, and two readers in two would have stopped for 28 of its 58 warnings: it is there to be read, not to block. Exit code 1 if there is one. `--strict`: only when the new function can become a call of the old one. As a git hook: the line `sci guard || true` in the file that `git rev-parse --git-path hooks/pre-commit` names, which is not in `.git/hooks` when the project sets `core.hooksPath`.

## `sci audit [folder]`

What is repeated or unused and worth cleaning, ten things at most: each with its places, why, the lines to win and the next command. Two figures, not to be mixed. **The list**: of 120 lines from 81 repositories nobody here had opened, two AI readers called 91 (Codex, 76 %) and 92 (Claude Sonnet, 77 %) worth doing, and each found 4 wrong. **The list once an agent has read each place**: one model, Claude Sonnet, kept 92 of the 120; of these, Codex, a model of another family that was not told so, called 84 useful (91 %) and 1 wrong. So the agent that asks for the list is told to open each place and to show only what it would change itself. A short or empty list is an answer; `--all` shows the rest, with why each is held back.

## `sci duplicates [folder]`

What the project holds several times, the surest to be worth merging first; with `--all`, also the constants, settings, queries and rules written in several places, in code, SQL, JSON, YAML or TOML, and where they already differ: two readers found about half of them worth writing once. Each set of places is told once; a shorter copy inside a longer one says which one it is part of.

## `sci fix [folder] [--apply]`

Remove duplicates: the diffs, or the files changed; with `--check "<command>"`, what your tests or compiler refuse is taken back; with `--name` or `--apply`, a compiler of your machine reads each correction in a copy first, one that runs nothing of your project (`--check auto` allows cargo, dotnet and the tsc of `node_modules`, that do; in C++, C#, Go, Rust, Kotlin and Swift nothing is written without a command of yours); it asks for the name of a new function where the code has none to give, and for its file where nothing says which one, answered with `--name '<id>=<name>(value as better: Type) -> Type in <file> // What it does.'`.

## `sci clean [folder]`

The work of an agent that writes once what the project writes several times, step by step, with the project's own 20 surest duplicates in it. Tell your agent: *run `sci clean` and follow it*. sci starts no agent and changes no file. `--step mend` takes the doubts from a file, `--doubts <file>`, or from a pipe that speaks within two seconds. `--lines`: the same to make the project shorter, the most lines first; that one has not been measured in this form.

## `sci unused [folder]`

Code that nothing names, and what would go with it; `--all` adds what is less sure, with the reason. `--patch` gives the diff and `--apply` takes out what the list calls safe, no more; with `--all`, also the less sure that sci knows how to cut. A file that a package of npm would ship, when nothing says whether the package is published, is told and stays, with `--all` too: `"private": true` in package.json says that it is not, and `--only <id>` takes one. Code of others copied into the project (a folder with their licence, a file they signed) is searched for names, never told nor changed, and counted. With `--check "<command>"` what your tests or compiler refuse stays. Passing your tests is not being right, so read the diff. An AI reader (Claude Sonnet) judged what it would take out with `--all`, on repositories written with agents and never opened here, twelve pieces of code a repository at most, for a bar of 90 %. First draw, 24 repositories: 100 of 118 should go (85 %), missed. After repairs, 24 others: 84 of 92 (91 %), passed; Codex, of another family, then read the same 92 and said 85 (92 %). On a later draw, without `--all`, Claude Sonnet would take out 128 of 150 (85 %). Most of what should have stayed is asked for by something that is not in the repository.

## `sci callers Class.method`

Who calls it, types and imports followed. The calls made through the interface, the trait or the parent class that it fills are listed apart, each with a `?`: they may land on it. So is a call from another language of the project (Swift to Kotlin, C++ to C) when no function of that name exists on the caller's side. A place that names it without calling it (given to another function, kept in a table) is listed after them, as `named, not called`, code before documents, five at most; `named` in the JSON. When no definition of the name was read, it says where the name is written and what was left out there.

## `sci slow --run <command>`

Runs your tests (Python with SQLite), then once more with ten times the rows, and says how many places repeat work; `--all` shows them: the statements sent as often as there are rows, from which line; the indexes that are missing, timed on a filled copy of your real schema. When only the tests add rows, theirs are multiplied and it says so; when your command works on a database that was there before, sci adds no row to it: what repeats is then counted in the one run, with the reason. It ends with the code of your command, said on the first line when it fails; tests that fail only in the second run are expected. `--against <commit>` before it: what changed since, in statements and rows. Your command runs for real: what it writes in such a database, or anywhere else, stays written, so give it a copy of what matters. A command in quotes may be followed by sci's own options: `sci slow --run "python3 app.py" --all`. `--base <file>` before it: your own SQLite database puts what counts for you first. It is opened to read, for its schema and the number of rows of each table; no value is read.

## `sci slow --list [folder]`

For an agent, `find_slow_code` over MCP: every function that may be slow, a line for each part of it, with what starts it and what costs, and how to sort them. Nothing is measured and most lines are not worth a change: the agent opens the code and keeps what is.

## `sci slow [folder]`

Without running anything: how many places may be slow, read in the source and not proven; `--all` shows them, with what starts the work and inside which loop.

How often that holds, on 184 places drawn from 110 public repositories and read by one judge, Gemini Helium, with the code open (Codex, given 26 of them, agreed on 21). The 158 of the kinds that are still told:

| what is told | the work is done as said | worth a change |
|---|---|---|
| a search of a list inside a loop | 40 of 40 | 4 |
| an insertion for each element | 15 of 15 | 2 |
| a query for each element | 14 of 15 | 4 |
| an index that is missing | 18 of 25 | 9 |
| a whole folder or table read each time | 9 of 14 | 5 |
| a page laid out again | 24 of 39 | 7 |
| text, storage and files written again | 9 of 10 | 1 |

It is a list of work that repeats, not of things to do: one place in five is worth a change.

## Over MCP, and with an agent

`--json` gives JSON everywhere, a refusal too: `{"error": …}`, exit code 2. Your home folder, a whole disk and `/tmp` are refused when they are no git repository, as they hold more than one project: `--anyway` reads them all the same. Over MCP (`sci mcp`) the agent has `find_existing_implementation`, `check_diff`, `find_duplicates`, `find_callers`, `audit` and `find_slow_code`, which only read. The work of `sci clean` is also a prompt, that Claude Code shows as `/mcp__sci__clean`. Claude Code asks before the first use of each: add `mcp__sci` to the allowed tools to avoid it.

**Cleaning with an agent.** `sci fix` writes only what it can prove by itself. For the rest, `sci clean` gives your agent the work in four steps: it writes; a fresh agent rereads and repairs; another one says its doubts, with a chance for each merge; a last one repairs those under 75. The rereading needs an agent that has not seen the writing: a subagent, or a new session when your client has none. The four steps run no test: your agent runs yours at the end, when it may. Nothing is committed before you have read it.

Measured on 30 December 2026 on eight repositories written with agents and not opened before, with these four requests given one by one by our script (the rereading has gained three points since, from faults found later): 114 of the 134 duplicates shown were written once (85 %). Codex, of another family than the writer and with the repository open, read all 114: 113 do what they did before (99.1 %) and it would merge 110 as they are (96.5 %). The tests of the eight projects pass as before. The limits: one judge, a model and not a person; one writer, Claude Sonnet; eight repositories, in Rust, Ruby, TypeScript and JavaScript. An earlier form of the last step missed our bar: 16 of 21 accepted.

The command itself, each session told only to follow `sci clean`, on public repositories written with agents and not opened before, in three draws:

| | duplicates written once | do what they did before | would be merged as they are | projects whose tests pass as before |
|---|---|---|---|---|
| first draw, 4 repositories | 53 of 67 (79 %) | 51 of 53 (96.2 %) | 48 of 53 (90.6 %) | 4 of 4 |
| second, 8 others | 108 of 142 (76 %) | 108 of 108 | 104 of 108 (96.3 %) | 7 of 8 |
| third, 4 others | 41 of 52 (79 %) | 41 of 41 | 41 of 41 | 4 of 4 |
| together | 202 of 261 (77 %) | 200 of 202 (99.0 %) | 193 of 202 (95.5 %) | 15 of 16 |

Our bars, for each draw: 97 % right, 90 % merged as they are, half of the duplicates written once, the tests as before everywhere. The first draw missed the first bar by one correction, with two faults: a leak repaired in passing, a path resolved twice. The second missed the last bar: a test compares an index kept in git with the code, and nobody had made that index again. It passes once the project's own command has run, and `sci clean` now names such files with their command. The third held all four.

The limits: each draw had its own version of the request, reworded after the one before, so the last line adds up three versions; the third, the one you have, was measured on four repositories only. One judge, Codex: a model and not a person. One writer, Claude Sonnet. TypeScript and JavaScript make seven of the sixteen repositories; Rust and Ruby, one each.

**The hook** that `sci init` installs answers at four moments (in Cursor, before a write and at the end only):

1. when a request arrives, at most six functions of the project that may do a part of it, and at most three of its libraries;
2. before a write that repeats an existing function, or adds one that nearly repeats it, the write is refused once, with the name of that function, its place, how it is declared and its code; when several are refused, the others in one line each. The same write sent again goes through. A copy so short that a call would save little (under five statements, and under 40 tokens saved) is not refused; `sci check` counts it and `sci check --list` shows it;
3. before a write that breaks a file, one line: this file could be read whole before and no longer can (a fault, or a form of the language that sci does not know; the language's own program is [asked first](../README.md#how-it-works) when it is on the machine: `python3`, `node`, `ruby`, `php`), with the first line at fault when it is sure of it. The write is not held. Cursor and Antigravity cannot show this line. In C, C++, C#, Go, Java, JavaScript, PHP, Python, Ruby, Rust, Swift and TypeScript; in Kotlin, whose grammar here is behind the language, only a bracket, a quote or a comment left open; wrong at most {n:broken.false} times in {n:broken.files} real changed files. `sci check` says it too;
4. when the agent is about to stop, one line for each function it wrote and left twice in the project, six at most, and the lines that only one of the two copies has, once. Not in OpenCode, whose plugins are told of no such moment.

While it reads the project for the first time it compares nothing, and says so in one line, once a session.

It answers in about {n:hook.time}, up to 4 s for a new file of 600 lines in a large project, and never holds a write longer than 8 s, whatever happens. Codex, Muse Code and the Antigravity app use what a project brings only once you trust it: open it there and accept.

## Limits of `sci slow` and `sci fix`

- **`sci slow` without `--run` does not know what is slow.** It reads the source and shows where work repeats. On 23 projects where two readers had listed the slow places, the first 50 functions by estimated cost held 34 of them, where chance holds 29 to 39: no better than luck. So it gives no estimate and no rank. Of 95 alerts, one reader called 13 useful. So by default it only says how many places there are, `--all` shows them, and `sci audit` never does.
- **`sci slow --run` takes any command**, not only tests: a script of what you do every day, on a copy of your data, counts what your real use sends.
- **`sci slow --run` sees only what your tests run**: Python with SQLite for now, and what is sent from a line of the project. With ten times the rows some of your tests fail, since they expect their own; what they send until then is counted all the same. Of the 47 places its first rule told, two readers who had not built it called 28 and 31 useful, 4 and 4 wrong. The lists since then were read on other public projects: two readers called 10 and 8 of 29 places useful, then one reader 11 of 40, 25 too small to matter and 4 wrong. Of those 40: missing indexes 4 of 7, repeats that grow with the rows 3 of 18, questions for each element of a list 4 of 15. The counts are true, but one question to SQLite takes microseconds. So by default it only says how many places it found; `--all` shows them, as counts to read, not as a list of things to change.
- **`sci fix`** proposes few corrections, and only sure ones; run your tests. On 30 repositories nobody here had used, 195 of the 207 corrections that tests cover passed them (94 %); nine in ten were in test code. In C++, C#, Go, Rust, Kotlin and Swift, `--apply` needs `--check "<your build and test command>"`, and a compiler alone (`--check auto`) is not enough: on 40 more repositories new to sci, a model that did not write them read the corrections one by one and found right 33 of 40 in C++, 37 of 40 in C#, 38 of 40 in Go, 33 of 40 in Rust and 38 of 40 in Java, and some of the wrong ones compile. It would have merged one in six as they were: most of the others, right as they are, had a name it wanted changed. Kotlin is not measured. Most of what it proposes waits for a name that you or your agent give. On 65 repositories of agents opened for the first time, it had something to propose for about one duplicate in fifteen. Of 40 such corrections, named and not yet built, two readers of two model families, who had not written them, each found 36 or 37 right, and would merge 25 and 32 as they were. Each correction says what a compiler made of it, or that none did; no test runs without `--check`. It refuses files with changes not committed.
