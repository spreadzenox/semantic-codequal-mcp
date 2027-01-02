# sci — what your project already has, for the agent that writes its code

[Français](README.fr.md) · [Commands](docs/COMMANDS.md) · [Results](docs/RESULTS.md) · [Add a language](docs/ADDING-A-LANGUAGE.md) · [Site](https://codequal.jpesquet.tech)

An agent that does not know your repository writes again what is already there. `sci` tells it, before it writes: *this function exists, here, and this library you already use does the other half*.

- **One program**, {n:size.binary}, nothing else to download. No service, no GPU, no account; no code leaves the machine.
- **Thirteen languages, one engine**: Python, TypeScript, JavaScript, Go, Rust, C, C++, C#, Java, Kotlin, Swift, Ruby, PHP. Java, Kotlin and Swift are the newest: the figures below are about the ten others.
- **Nothing for the agent to remember.** `sci init` connects Claude Code, Codex, Cursor, opencode, Antigravity or Muse Code: the answers come at each request and before each write.

```sh
curl -fsSL https://codequal.jpesquet.tech/install.sh | sh
cd your-project && sci init
```

MIT or Apache-2.0.

## What the agent sees

You ask for a helper that shows a file size to people. The agent drafts one for [rich](https://github.com/Textualize/rich):

```python
def human_size(n):
    """Size in bytes as text for people, 1 kB is 1000 bytes."""
    units = ["bytes", "kB", "MB", "GB", "TB", "PB"]
    i = 0
    while n >= 1000 and i < len(units) - 1:
        n /= 1000
        i += 1
    return f"{n:.1f} {units[i]}"
```

```text
$ sci find --code draft.py --path rich/show.py
Read decimal in rich/filesize.py: written otherwise, it may do this job, but not every result is the same. Extend it, or call it if that difference does not matter.

 58 %  rich/filesize.py:52  decimal
       not interchangeable: with n=5, one returns "5.0 bytes" and the other returns "5 bytes"; they differ by f"{:.1f} {}" / nothing, i / "kB", n / _to_str and 12 more in these statements; 4 statements differ
```

No line of the two is the same. sci read the names, the calls and the shape of both, then ran them side by side to say where they differ. For a function the project does not have, it answers `sci is not sure of any of these`, and names the closest, three at most, to open before you write it again.

## Commands

| | | how far to trust it |
|---|---|---|
| `sci init` | connects the agents of this project; `--dry-run` shows what would be written | |
| `sci find split a list into chunks` | the functions of the project, then of its libraries, that do what these words say; `--code draft.ts --path src/new.ts` from a draft | the right one in the first five: see [Measured](#measured) |
| `sci check [--base main]` | what your changes repeat, with the correction when it can be written; `--list` gives an agent all there is to compare | the few it tells are the surest; `--list` is to be opened and sorted |
| `sci guard` | the same before a commit, three things at most | speaks at one commit in ten; half of its warnings are worth stopping for |
| `sci audit [folder]` | what is repeated or unused and worth cleaning, ten things at most | seven in ten worth doing; nine in ten once an agent has opened each place |
| `sci duplicates [folder]` | all that the project holds several times, the surest first; `--all` adds constants, settings, queries and rules | nearly all true; half to two in three worth merging |
| `sci clean [folder]` | the work of an agent that writes once what is written several times. Tell yours: *run `sci clean` and follow it* | 200 of 202 corrections right, 193 would be merged as they are |
| `sci fix [folder] [--apply]` | the corrections sci can write by itself; `--check "<your tests>"` takes back what they refuse | few, and sure |
| `sci unused [folder]` | code that nothing names; `--patch` gives the diff, `--apply` takes out what is safe | nine in ten should go |
| `sci callers Class.method` | who calls it, types and imports followed | of the targets it knows, 99 in 100 are right |
| `sci slow --run "<your tests>"` | runs them, then again with ten times the rows: the queries sent for each row, the indexes missing. Python with SQLite | the counts are exact; whether they matter is yours to say |
| `sci slow --list [folder]` | for an agent: every function that may be slow, to open and sort | a list to sort, not an answer |

Exit code 1 when `check` or `guard` has something to say, that of your command after `slow --run`, `--json` everywhere. Your code is changed only by `--apply`; `sci init` writes its configuration. `sci --help` lists every option. **How each was measured, which bars were missed, and how to read each answer: [docs/COMMANDS.md](docs/COMMANDS.md).**

**Over MCP** (`sci mcp`) the agent has `find_existing_implementation`, `check_diff`, `find_duplicates`, `find_callers`, `audit` and `find_slow_code`, which only read.

**The hook** that `sci init` installs answers at four moments: when a request arrives, with the functions that may do a part of it; before a write that repeats an existing function, which is refused once, with the name and the code of that function; before a write that breaks a file, with one line; and when the agent is about to stop, for each function it leaves twice in the project. It answers in about {n:hook.time}, and never holds a write longer than 8 s. [What it says, and to which agent](docs/COMMANDS.md#over-mcp-and-with-an-agent).

**In CI**:

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v5
```

It writes in the summary of the job what the pull request repeats. Two models that vote find half of these alerts worth acting on, a stricter reader one in six, so the job only fails if you ask for it, with `fail: true`.

## Measured

Everything below was measured on public repositories, each pinned to a commit: [`corpus.json`](bench/v4/corpus.json) and [`unseen.json`](bench/v4/rivals/unseen.json). How, what failed and the full tables: [docs/RESULTS.md](docs/RESULTS.md).

**Finding a function written again.** A model wrote functions again from their description, without seeing their code, in 11 repositories in ten languages that nobody had looked at. Nothing in sci was tuned on them. Where does the tool put the original?

| {n:near.n} rewrites | first | in the first five |
|---|---|---|
| **sci** | **{n:near.first.sci}** | **{n:near.five.sci}** |
| jscpd 5.4.4, loosest settings | {n:near.first.jscpd} | {n:near.five.jscpd} |
| semble 0.9.2 | {n:near.first.semble} | {n:near.five.semble} |
| codebase-memory | {n:near.first.cbm} | {n:near.five.cbm} |

**A few lines that a small function already does.** People who shorten code leave a trace: a commit where a few lines become a call to a function that was already there. In 2,715 such commits of 654 public repositories that sci had never read, it was given the function as it was before. The one the author called was among its first three for 58.7 % of the commits, where a plain word search has it for 43.9 %; C (47 %) and C++ (43 %) stay under half. When sci keeps to the 15 % of cases it is surest of, one model reader called 66 of 100 of its answers a call to make as they stand, under the 80 it was asked for. So sci never says this by itself: `sci find --code`, `find_existing_implementation` and `sci check --list` say "may do these lines", and you judge.

**The duplicates of a repository.** The same and 8 more, 19 repositories, read blind: should these copies be merged?

| | reported | useful | useful in all, estimate |
|---|---|---|---|
| **sci** | {n:dup.told.sci} | **{n:dup.sci}** | **{n:dup.found.sci}** |
| codebase-memory | {n:dup.told.cbm} | {n:dup.cbm} | {n:dup.found.cbm} |
| PMD CPD | {n:dup.told.pmd} | {n:dup.pmd} | {n:dup.found.pmd} |
| jscpd, set to find everything | {n:dup.told.jscpd} | {n:dup.jscpd} | {n:dup.found.jscpd} |

**Knowing where a call goes.** Share of all calls, standard and installed libraries included, whose exact target is known:

| C | PHP | Go | Rust | C# | C++ | TypeScript | Python | Ruby | JavaScript |
|---|---|---|---|---|---|---|---|---|---|
| {n:calls.c} | {n:calls.php} | {n:calls.go} | {n:calls.rust} | {n:calls.csharp} | {n:calls.cpp} | {n:calls.typescript} | {n:calls.python} | {n:calls.ruby} | {n:calls.javascript} |

Checked against the compilers and against programs traced while they run: 99 to 100 % of these targets are right.

**Speed.** On four cores that do nothing else, 1 million lines of ten languages in equal parts are read in 8 to 10 s the first time and 4 million in 32 to 41 s. A single large project can take longer: 32 s for 406,000 lines of C# on a busy machine with four shared cores, where its whole report of duplicates took 69 s. An edit then costs 0.2 s, and a request waits at most 0.3 s on 1 million lines, 0.9 s on 4 million, 95 times in 100.

**Real agents.** On requests taken from the history of real repositories, chosen because an agent had then written again a function that was there, the agents reuse the existing function far more often with version 5:

| | tasks, runs | without sci | with sci | tokens read | time |
|---|---|---|---|---|---|
| Claude Sonnet 5.6 | 33, twice | 9 of 66 | **43 of 66** | +1 % | +36 s |
| Codex | 12, once | 5 of 12 | **9 of 12** | −5 % | −27 s |
| Gemini Helium | 21, once | 1 of 21 | **11 of 21** | +15 % | +20 s |
| Muse Ember 1.1 | 21, twice | 2 of 42 | **20 of 42** | +16 % | +43 s |

These are hard cases, not everyday work: on other tasks, where the agents already find the function nine times in ten, version 4 changed nothing that could be proven. Over fifty requests in a row in six projects, 51 to 63 % fewer functions written twice were left, and no fewer slow places. [The details, and what was missed](docs/RESULTS.md#8-real-agents).

**Repositories kept sealed until the end.** Thirty-one repositories in thirteen languages, opened once by the finished program, against bars written before. Unused code called safe: 91 % right, held. All the others are missed: duplicates told by default, 49 % worth merging for 80; the first lines of `sci audit`, 70 % useful for 90; duplicates found, 58 % of what one reader saw for 85; slow places, 2 %: without running your code, sci does not know what is slow. [The table](docs/RESULTS.md#11-repositories-kept-sealed-until-the-end).

## How it works

```text
source ─▶ tree-sitter ─▶ one small adapter per language ─▶ one tree, one vocabulary
                                                             │
        names, types, call targets · copies · search · chance · execution · correction
                          (each written once, for every language)
```

- **Search** joins the words of the code, its calls and shape, and a table of meanings of {n:meaning.size} trained for this (no network to run: 0.1 s for 100,000 lines).
- **Chances** come from small decision trees, under 100 KB each, the same for every language: a language they never saw gets nearly the same accuracy. For `find --code` and `check`, a network of 8.2 MB then reads the two functions side by side, and both opinions are averaged.
- **Execution** runs the two functions in an interpreter of our tree, inside sci: no process, no file, no network, no code of yours handed to the machine. It compares them on generated situations, and shows the first one where they differ.
- **The language's own opinion**: before `sci` says that a Python, JavaScript, Ruby or PHP file is no longer read whole, in the hook, `sci check` or `sci guard`, it asks `python3`, `node`, `ruby` or `php`, if it finds it in your `PATH`, to read the text without running it (`ast.parse`, `--check`, `-c`, `-l`). It does so in an empty private folder, without your environment variables except `HOME` and a `PATH` from which the project's folders are taken out. If the language reads the file, or gives no answer in time (one second before a write, five for `check` and `guard`), nothing is said. No other file has this check, and there is no setting to switch it off.
- **Libraries**: the standard library of each language is built in; installed packages are read once per version, on your machine. For Java and Kotlin, `sci` reads the declarations in the compiled jars that Maven and Gradle keep, without running or downloading anything.

The index lives in `.git/sci-v4`. Delete it whenever you like.

## Limits

- **A chance is not a proof.** "Same results in 120 generated situations" is evidence, not a theorem.
- **What is true is not always worth a change**, so sci tells two figures. A copy it tells is nearly always one (99 times in 100). Worth writing once is another matter: 64 to 71 in 100 of the long ones (eight statements or more), 49 to 52 of the others, less in a project that has few copies. These are shares found for a kind of answer in four draws of repositories, by model readers, not by maintainers, and not a chance of each answer. The four do not agree closely. Long copies, in projects with 15 copies or more: 71, 66, 75, then 67 in 100. Short ones, in projects with 50 or more: 64, 46, 48, then 45. Each draw also tested the figures told before it, and none of the four found them all right. The figures told now are the four draws together. What sci finds less likely is counted at the end, and shown by `--all`.
- **Libraries**: the right function is in the first five answers {n:libs.top5} of the time. Functions of the standard libraries are found best; those of small packages are seldom sure enough to be announced.
- **`sci slow` without `--run` does not know what is slow**: it reads the source and shows where work repeats. With `--run` it sees only what your tests run. [How often each was right](docs/COMMANDS.md#limits-of-sci-slow-and-sci-fix).
- **`sci fix`** writes few corrections; run your tests. In C++, C#, Go, Rust, Kotlin and Swift `--apply` writes only with them, `--check "<your tests>"`: too many corrections compiled and were wrong. It refuses files with changes not committed.
- **JavaScript and TypeScript without types** are where most unknown calls are.
- Judged by the author's side: readers were AI models, blind to the tool, not people.
- Linux and macOS, x86-64 and arm64. No Windows build.

## From version 3

One program replaces the binary, the models to download and the depth levels. Gone: `depth`, `.sci-gate.toml`, the HTTP transport, bounded equivalence proofs, and the twelve tools beside the four above. `sci init` writes the new configuration. Version 3.2 stays available under its tag.

## Build it

```sh
cargo build --locked --release -p sci-app     # target/release/sci
```

## License

MIT or Apache-2.0, at your option. Declarations of standard libraries and packages, and what the models were trained with: [THIRD-PARTY.md](THIRD-PARTY.md).
