# `sci clean` on repositories nobody had opened: three draws

What is asked: does a user who only says "run `sci clean` and follow it" get duplicates written once, without a change of behaviour, in a form
a maintainer would merge? Each draw had its protocol written before its repositories were chosen or opened. This page says what they had in common and
what changed. The repositories are public and written with agents; they are told by language and size only.

## Common to the three

- **Order.** One list of 599 repositories, less those any of our other work had named and those kept sealed, sorted by the sha256 of
  `clean:` and the name. The first that pass are taken.
- **Conditions.** 1,000 to 60,000 lines, 4 families of duplicates or more told by sci, at least 10 tests, and the project's own tests green
  twice in a row without network.
- **Run.** One session of Claude Sonnet 5.6 a repository. It is told to run `sci clean` and follow it to its end, that it may start
  subagents, where to keep its notes, and that the project cannot be run there. Its rights: read, write, look at git, and sci. A
  session that ended is never run again, whatever it did.
- **Tests.** Before and after, on a public runner, without network.
- **Judge.** Codex, with the repository open before and after, on every family the session corrected. Two questions: does the project do
  exactly what it did before; would you merge it as it is.
- **Written once** is counted by [count.py](count.py), not by a model: the diff took away 30 % of the lines of all the places of a
  family but one. Out of the families `sci clean` tells, twenty at most.
- **Bars, for each draw alone.** Right 97 %, accepted 90 %, written once 50 %, tests as before in every repository.
- Nothing of the program, the request or the scripts changes between the first session of a draw and the last answer of the judge.
- **Every draw stays.** One is never told without the others.

## What each had of its own

| | first | second | third |
|---|---|---|---|
| written, UTC | 30 December 2026 | 30 December, 20:12 | 31 December, 01:55 |
| repositories | 4 | 8 | 4 |
| at most of a language | 2 | 3, JavaScript and TypeScript being two | 2, with a place kept for Python and one for Rust |
| taken from | the first 60 of the order | what the first draw had left of them | the 61st of the order and after |
| the request | first version | reworded after the faults of the first draw | a few sentences changed after the second |
| program, sha256 | `882b8231b1eb` | `0fb8c5e804d7` | `230f04f05cfe` |

The third was made because the second had neither Python nor Rust, and because the request had moved since. With about 40 corrections, 97 %
leaves room for one that is wrong: this was written before. In the third, "tests as before" allowed the project's own command for a
generated file when the agent had named it, the result without it being told as well; nothing needed it.
