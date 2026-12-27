# sci — what your project already has, for the agent that writes its code

[Français](README.fr.md) · [Results](docs/RESULTS.md) · [Add a language](docs/ADDING-A-LANGUAGE.md) · [Site](https://codequal.jpesquet.tech)

An agent that does not know your repository writes again what is already there. `sci` tells it, before it writes: *this function exists, here, and this library you already use does the other half*.

- **One program**, {n:size.binary}, nothing else to download. No service, no GPU, no account; no code leaves the machine.
- **Ten languages, the same for all**: Python, TypeScript, JavaScript, Go, Rust, C, C++, C#, Ruby, PHP.
- **Nothing for the agent to remember.** `sci init` connects Claude Code, Codex, Cursor, opencode or Antigravity: the answers come at each request and before each write.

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
`decimal` in rich/filesize.py may serve: read it before writing.

 38 %  rich/filesize.py:52  decimal
       not interchangeable: with n=5, one returns "5.0 bytes" and the other returns "5 bytes"; 6 statements differ
```

No line of the two is the same. sci read the names, the calls and the shape of both, then ran them side by side to say where they differ. For a function the project does not have, it answers `Nothing here surely does this job`, and names the closest one.

## Commands

| | |
|---|---|
| `sci init [claude\|codex\|cursor\|opencode\|antigravity]` | connect the agents of this project; `--dry-run` shows what would be written |
| `sci find split a list into chunks` | functions of the project, then of its libraries, that do what these words say |
| `sci find --code draft.ts --path src/new.ts` | the same, from a draft |
| `sci check [--base main]` | what your changes repeat, with the correction when it can be written; exit code 1 if something is found |
| `sci duplicates [folder]` | what the project holds several times, the surest to be worth merging first |
| `sci fix [folder] [--apply]` | remove duplicates: the diffs, or the files changed; with `--check "<command>"`, what your tests or compiler refuse is taken back |
| `sci callers Class.method` | who calls it, types and imports followed |
| `sci slow [folder]` | work that grows faster than the data |

`--json` gives JSON everywhere. Over MCP (`sci mcp`) the agent has `find_existing_implementation`, `check_diff`, `find_duplicates` and `find_callers`, which only read. Claude Code asks before the first use of each: add `mcp__sci` to the allowed tools to avoid it.

**The hook** that `sci init` installs answers at three moments:

1. when a request arrives, at most six functions of the project that may do a part of it, and at most three of its libraries;
2. before a write that repeats an existing function, the write is refused once, with the source of that function. The same write sent again goes through;
3. before a write that an existing function could shorten, a note of one to four lines.

It answers in about {n:hook.time}, and never holds a write longer than 8 s, whatever happens. Codex and the Antigravity app use what a project brings only once you trust it: open it there and accept.

**In CI**:

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v4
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

**Speed.** On four cores, 1 million lines are read in 8 to 10 s the first time and 4 million in 32 to 41 s. An edit then costs 0.2 s, and a request waits at most 0.3 s on 1 million lines, 0.9 s on 4 million, 95 times in 100.

**Real agents.** With version 4, Codex reused the existing function in {n:live.sci} trials on hard tasks, against {n:live.none} without sci: the difference is not proven. It took 7 s more per task and read 22 % more tokens. Three other models, on a build made before the release: no proven effect either, and one sentence in `AGENTS.md` did as well with the model we tried.

## How it works

```text
source ─▶ tree-sitter ─▶ one small adapter per language ─▶ one tree, one vocabulary
                                                             │
        names, types, call targets · copies · search · chance · execution · correction
                          (each written once, for the ten languages)
```

- **Search** joins the words of the code, its calls and shape, and a table of meanings of {n:meaning.size} trained for this (no network to run: 0.1 s for 100,000 lines).
- **Chances** come from small decision trees, under 100 KB each, the same for every language: a language they never saw gets nearly the same accuracy. For `find --code` and `check`, a network of 8.2 MB then reads the two functions side by side, and both opinions are averaged.
- **Execution** runs the two functions in an interpreter of our tree, inside sci: no process, no file, no network, no code of yours handed to the machine. It compares them on generated situations, and shows the first one where they differ.
- **Libraries**: the standard library of each language is built in; installed packages are read once per version, on your machine.

The index lives in `.git/sci-v4`. Delete it whenever you like.

## Limits

- **A chance is not a proof.** "Same results in 120 generated situations" is evidence, not a theorem.
- **Nearly half of the duplicate report is not worth merging**: of 69 read, 54 % are useful (39 to 68 %). What sci finds less likely is counted at the end, and shown by `--all`.
- **Libraries**: the right function is in the first five answers {n:libs.top5} of the time. Functions of the standard libraries are found best; those of small packages are seldom sure enough to be announced.
- **`sci slow` is off by default**: on projects never seen, readers would have acted on {n:slow.useful} alerts. It is a lead for who asks.
- **`sci fix`** proposes few corrections, and only sure ones; run your tests. On 30 repositories nobody here had used, {n:fix.passed} of the {n:fix.covered} corrections that tests cover passed them ({n:fix.pct}); nine in ten were in test code. C++ was at 12 of 21 before and could not be measured again: there, `--apply` needs `--check`. It refuses files with changes not committed.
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
