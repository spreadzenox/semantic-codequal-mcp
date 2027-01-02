# `sci clean`: what the three draws gave

Protocol: [PROTOCOL.md](PROTOCOL.md). Counts: `count.py <draw>...`; the last column comes from the runners.

| | written once | right | accepted | tests as before |
|---|---|---|---|---|
| first, 4 repositories | 53 of 67 (79 %) | 51 of 53 (96.2 %) | 48 of 53 (90.6 %) | 4 of 4 |
| second, 8 | 108 of 142 (76 %) | 108 of 108 | 104 of 108 (96.3 %) | 7 of 8 |
| third, 4 | 41 of 52 (79 %) | 41 of 41 | 41 of 41 | 4 of 4 |
| together | 202 of 261 (77 %) | 200 of 202 (99.0 %) | 193 of 202 (95.5 %) | 15 of 16 |

- **First: missed**, by one correction on "right". The two faults: a leak repaired in passing, a path resolved twice.
- **Second: missed**, on the tests. In one repository 1,070 tests passed and 1 failed: it compares an index kept in git with the code, and the agent had not made
  the index again. After the project's own command the 1,071 pass. `sci clean` has named such files with their command since.
- **Third: held**, the four bars.

## By repository

| draw | language | lines | written once, of told | right | accepted |
|---|---|---|---|---|---|
| first | TypeScript | 56,141 | 12 of 20 | 12 | 11 |
| | Go | 17,300 | 19 of 20 | 17 | 17 |
| | Python | 7,009 | 10 of 13 | 10 | 9 |
| | TypeScript | 16,893 | 12 of 14 | 12 | 11 |
| second | TypeScript | 24,487 | 17 of 20 | 17 | 15 |
| | TypeScript | 58,124 | 19 of 20 | 19 | 19 |
| | C# | 51,830 | 6 of 20 | 6 | 5 |
| | JavaScript | 7,182 | 9 of 12 | 9 | 9 |
| | JavaScript | 10,408 | 17 of 20 | 17 | 17 |
| | TypeScript | 23,575 | 8 of 10 | 8 | 8 |
| | Go | 26,567 | 19 of 20 | 19 | 18 |
| | Go | 24,841 | 13 of 20 | 13 | 13 |
| third | C# | 13,760 | 13 of 20 | 13 | 13 |
| | Ruby | 4,083 | 6 of 6 | 6 | 6 |
| | Python | 9,110 | 10 of 11 | 10 | 10 |
| | Rust | 9,872 | 12 of 15 | 12 | 12 |

The second draw had 144 families when it was chosen and 142 when the program that was run told them.

## What it cost

Tokens weighted by list price (written to the cache 2, read from it 0.1, input 1, output 5), subagents counted: 1.59 M a repository in the first draw,
1.71 M in the second, 1.41 M in the third. A session took 4 to 11 minutes. In the sixteen, the first of the four steps was run by the session itself and each of the others by a fresh agent.

## What it does not show

- The sums mix three versions of the request. The last one, the one that ships, was measured on the four repositories of the third draw only: 41 corrections
  without a fault leave a true rate of faults of up to 7 % possible (95 %).
- One judge, a model. No person reread the 202.
- One writer, Claude Sonnet 5.6. Another model may do worse or better.
- One session a repository: how much two sessions differ is not known.
- Seven of the sixteen are TypeScript or JavaScript, Ruby and Rust have one each, and Java, PHP, Kotlin and Swift none.
- In the first draw the type checkers had new messages in two projects, 7 and 2, though their tests pass.
- The 59 families not written once are not faults by themselves: an agent may leave a family and say why. They were not judged.
