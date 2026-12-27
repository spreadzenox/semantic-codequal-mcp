# sci against the other tools: the protocol

`./run.sh <sci binary>` replays everything and writes `results/`. The tables there are
printed by the scripts; no number is typed by hand. The rivals' answers and times are kept, so only
sci runs again: under an hour on this machine (half an hour without the times, `FAST=1`), plus the judging of what the new sci says for the
first time (listed at the end; `evaluate.py add` and `newer.py add` take the verdicts, and the reports count them).
`results/newer.md` alone is not replayed: it compares two reports of sci, and needs the answers of both.

## Who is compared

Free, local, official releases, checked by digest in `install.sh`. State of 26 December 2026.

| Tool | Version | Why it is here |
|---|---|---|
| [jscpd](https://github.com/kucherenko/jscpd/releases/tag/v5.4.4) | 5.4.4, 17 December 2026, MIT | the best known copy detector; near-miss copies, MCP server |
| `jscpd --semantic` | same, model CodeRankEmbed (MIT, 548 MB) | the only rival that claims rewritten functions in our ten languages; "experimental" by its own words |
| [PMD CPD](https://github.com/pmd/pmd/releases/tag/pmd_releases/7.30.0) | 7.30.0, 27 November 2026, BSD style | the classic one |
| [dupehound](https://github.com/Rafaelpta/dupehound) | 0.1.2, 21 June 2026, MIT | made for code written by agents; `check` on a change |
| [fossil](https://github.com/yfedoseev/fossil-mcp) | 0.1.8, 9 April 2026, Apache-2.0 | clones, for agents, MCP server |
| [codebase-memory](https://github.com/DeusData/codebase-memory-mcp) | 0.13.0, 9 December 2026, MIT | the most used code index for agents that also has "similar" and "related" links and a search by meaning |
| [semble](https://github.com/MinishLab/semble) | 0.9.2, 15 December 2026, MIT | code search for agents; no duplicate report, so tasks 2 and 3 only |
| [Semgrep](https://github.com/semgrep/semgrep) | 1.190.0, 17 December 2026, LGPL-2.1 | task 2 only, see below |

**Semgrep cannot express task 1.** A rule describes code written in advance and matches one
place at a time; nothing in it says "these two places are alike". For task 2 the nearest rule is
the draft itself taken as a pattern: it is measured, with a control (the original as its own
pattern) that shows the rules work.

**Left out, and why.** treepeat (no C, C++, C# or Ruby), codeclone (Python only), similarity-ts
(TypeScript, Python and Rust; the rest experimental), fallow (JavaScript and TypeScript), reprise
(no release), ast-grep (same limit as Semgrep), codegraph and serena (symbols and calls, no
likeness), cocoindex-code (1 GB of torch; semble covers the kind), grepai and claude-context
(need an embedding server or an account).

## The same files for all

`trees.py` keeps the sources of the main language of each repository and drops tests, vendored
and generated files by rules written there. Every tool reads that same folder. So this does not
measure how well a tool ignores files by itself.

- `dev`: two repositories per language, drawn by hash among those of 3 000 to 40 000 lines.
  **sci's pair model learned from pairs of these repositories.** The rivals' settings are chosen
  on them too.
- `fresh`: one repository per language that no model of ours has seen and on which no setting
  was chosen, drawn with a fixed seed among those of 150 to 299 stars (`pick.py`). This is the
  part to trust for precision.

The rules let one built bundle through (`react-i18next.js`, at the root of its repository). Every
tool compared it with its sources; it stays, since it was found while reading the results.

## Settings

sci runs at its default. Each rival is tried with several settings (`tools.py`), and keeps the
one with the best mean of two F1 on the `dev` repositories: on pairs labelled before, for another
purpose, by a jury of open models (sci's own first pass had proposed those pairs, a bias), and on a
first round of the blind judgments below, which came from all the tools. The first alone chose for
jscpd a setting whose reports were nearly all noise. The whole table is in
`results/settings.md`; `settings.json` is then frozen. jscpd has three rows: the chosen setting, the
one it ships with, and its strict kinds only (copies and renamed copies).

## Task 1: duplicated code

1. Reports become families: two reports that share a place (half of their lines) are one family,
   for all tools alike. Otherwise a tool that lists ten copies as 45 pairs would count 45 times.
2. In every repository, 2 families of each tool are drawn by hash (4 for sci, whose faults we
   want to know). The same dice for all, so tools that agree are judged on the same pairs.
3. The pairs are mixed and shown without the tool's name (`rubric.md`): worth merging, same text
   but not worth it, or false. The judge is Claude, in sessions that saw neither the tools nor
   this file; another session reads a part again. These judgments measure; they never train.
4. The interval is a bootstrap over repositories. "Useful in all" multiplies the share by the
   number of families, repository by repository.
5. What the others miss: for each family judged worth merging, whoever drew it, does the whole
   report of each tool contain it? "Drawn from other tools" leaves out a tool's own draws, which
   it finds by construction.

Known pairs are used too: the table of settings gives, for each tool, how many of the jury's
duplicates it reports (`results/settings.md`). `misses.py` and `useless.py` list sci's faults for those who
build it (`results/sci-misses.txt`, `results/sci-useless.md`).

### The same for a later report of sci, and on repositories nobody had looked at

`newer.py` judges a new report of sci in the same way (`results/newer.md`) and says what another bar would give
(`results/bars.md`). The list of what the first report missed was given to those who built the new one, and it
named places of `fresh`: `fresh` no longer measures anything new. `results/clean.md` does: sci,
jscpd, PMD CPD and codebase-memory on the repositories of `unseen.json`, 4 families each at most, one
draw, readers who see no name. A pair read earlier is not read again, except thirty in each round, to count how often a
reader says the same twice. One of the twenty repositories was withdrawn after the draw because of its
nature (an exploit kit).

## Task 2: rewritten functions

The blind rewrites of the search bench, seven languages, long and short: a model that saw only
a description wrote the function again. Found = same file, half of the lines. "Asked": the tool
is given the draft or the sentence. "Written": the drafts are added to the repository as new
files (a method inside a class, so that the file parses) and the tool looks for duplicates, with looser settings than in task 1 to give each its chance;
as a control, the original itself is added in place of the draft.
codebase-memory's search by meaning gives names without lines: the name is compared.
Of 699 rewrites, 683 are asked: the original of the other 16 could not be located in the
repository. sci answers with at most 5 places and semble with 20, so "first 5" is the fair column.
The rewrites were used to tune sci's search during its making; the rivals never saw them.

The clean version is `unseen.py` and `results/unseen.md`: new repositories, outside every list of ours,
and functions described then written again by Claude Sonnet, in separate sessions, after the binary they judge.
No model of sci learnt from them and nothing was tuned on them, up to the binary named in the table; once a later
one has been tuned after reading it, the set is spent. `jscpd --mcp` needs a quarter of an hour of our machine for each repository, so it was asked on eleven of them (the smaller of each language, and both in Python).

## Task 3: at the time of the edit, and the cost of a report

100 000 lines of Python, one draft: first question, same question again, question after a file has
changed. The tools take turns on the same machine. Wait time and processor time are both given:
this machine is shared and slow, so the processor time is the one to compare. `jscpd --semantic` is
absent here: at about half a second of processor per function it does not end on this machine. The
repository is writable here, so that sci keeps what it read in `.git/sci-v4` as it does for its users (hook4, the binary
timed, stopped with an error on a read-only one; hook17 falls back to the user's cache). Every question starts the program again; a
server that stays up (sci, semble, codebase-memory and jscpd have one) answers the second one faster.
`cost.py` times one whole report on one repository a language, the tools in turn.

## Isolation, and where the answers come from

No network (`cage.sh`: user, mount and network namespaces, our home and `/tmp` hidden, the
repository read only), no account, no telemetry.

The rivals' answers to task 1, and those of semble, `jscpd --mcp` and Semgrep to task 2, were obtained on
26 December 2026 in a rented container cut from the network, with the same scripts (`--bare`), without
sci and without any secret. That is over: it cost 8.64 $, and nothing here calls it any more. Everything
else ran on our machine. An answer does not depend on the machine; a time does, so every
time published comes from our machine, except that of `jscpd --semantic`, which does not end there: 7 081 s
of waiting and 11 198 s of processor for the 30 repositories on two cores of the container.

Because our machine is slow, codebase-memory, the four copy detectors and the controls ran task 2 on 14
of the 66 repositories (two a language, the first in alphabetical order). The second table of
`results/rewrites.md` compares all the tools on those 14. The "similar" links of
codebase-memory come from the container except in C#. codebase-memory sometimes gives up at start on a busy machine ("daemon could not start within 30000 ms"); it is
asked again.

The model of `jscpd --semantic` (548 MB) can be deleted once its answers are in the work folder.
