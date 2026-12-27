# Rewritten functions that no model of sci learnt from and nothing was tuned on

241 questions, 19 repositories, ten languages. Seed `unseen-rewrites-1`. How they were made: `unseen.py`.
The descriptions and the rewrites were written by Claude Sonnet, in separate sessions, after the binary they judge. The repositories are small (3,000 to 12,000 lines): compare the tools within this table, not with other tables.
One repository was withdrawn after the draw because of its nature (an exploit kit); it counts for no tool.
sci: binary 00ea5d20a1abceb1. jscpd 5.4.4 (17 December 2026), codebase-memory 0.13.0 (9 December 2026), semble 0.9.2 (15 December 2026).

| Tool | Given | Long: first | first 5 | anywhere | Short: first | first 5 | anywhere | Asked | Failed | Places per answer |
|---|---|---|---|---|---|---|---|---|---|---|
| sci | draft | 115/121 | 119/121 | 119/121 | 107/120 | 114/120 | 114/120 | 241 | 0 | 5 |
| sci, words | sentence | 103/121 | 118/121 | 118/121 | 98/120 | 114/120 | 114/120 | 241 | 0 | 5 |
| semble | draft | 50/121 | 101/121 | 110/121 | 52/120 | 94/120 | 109/120 | 241 | 0 | 20 |
| semble, words | sentence | 54/121 | 85/121 | 97/121 | 45/120 | 82/120 | 97/120 | 241 | 0 | 20 |
| codebase-memory | draft | 0/121 | 0/121 | 13/121 | 0/120 | 4/120 | 12/120 | 241 | 0 | 20 |
| codebase-memory, words | sentence | 25/121 | 53/121 | 72/121 | 30/120 | 62/120 | 89/120 | 241 | 0 | 20 |
| codebase-memory, as text | draft | 36/121 | 61/121 | 85/121 | 32/120 | 49/120 | 72/120 | 241 | 0 | 20 |

Cells are counts: originals found / questions asked. Failed: questions that the tool could not read or answer; they count as not found.

The same on the 11 repositories where jscpd was asked too:

| Tool | Given | Long: first | first 5 | anywhere | Short: first | first 5 | anywhere | Asked | Failed | Places per answer |
|---|---|---|---|---|---|---|---|---|---|---|
| sci | draft | 67/71 | 70/71 | 70/71 | 64/72 | 68/72 | 68/72 | 143 | 0 | 5 |
| sci, words | sentence | 61/71 | 69/71 | 69/71 | 59/72 | 67/72 | 67/72 | 143 | 0 | 5 |
| semble | draft | 30/71 | 59/71 | 65/71 | 30/72 | 54/72 | 63/72 | 143 | 0 | 20 |
| semble, words | sentence | 33/71 | 51/71 | 57/71 | 33/72 | 52/72 | 58/72 | 143 | 0 | 20 |
| jscpd --mcp, low bars | draft | 58/71 | 59/71 | 59/71 | 51/72 | 56/72 | 58/72 | 143 | 0 | 1 |
| codebase-memory | draft | 0/71 | 0/71 | 8/71 | 0/72 | 3/72 | 8/72 | 143 | 0 | 20 |
| codebase-memory, words | sentence | 14/71 | 31/71 | 46/71 | 20/72 | 41/72 | 56/72 | 143 | 0 | 20 |
| codebase-memory, as text | draft | 23/71 | 35/71 | 52/71 | 19/72 | 28/72 | 40/72 | 143 | 0 | 20 |

jscpd has no way to be asked with a sentence.

In the first five, by language:

| Tool | python | typescript | javascript | go | rust | c | cpp | csharp | ruby | php |
|---|---|---|---|---|---|---|---|---|---|---|
| sci | 26/26 | 20/20 | 13/13 | 18/26 | 26/26 | 26/26 | 26/26 | 26/26 | 26/26 | 26/26 |
| sci, words | 26/26 | 20/20 | 13/13 | 21/26 | 23/26 | 26/26 | 25/26 | 26/26 | 26/26 | 26/26 |
| semble | 19/26 | 16/20 | 11/13 | 18/26 | 21/26 | 23/26 | 18/26 | 23/26 | 23/26 | 23/26 |
| semble, words | 21/26 | 18/20 | 10/13 | 12/26 | 15/26 | 16/26 | 16/26 | 22/26 | 22/26 | 15/26 |
| codebase-memory | 0/26 | 1/20 | 0/13 | 0/26 | 1/26 | 0/26 | 1/26 | 0/26 | 0/26 | 1/26 |
| codebase-memory, words | 16/26 | 10/20 | 6/13 | 9/26 | 12/26 | 10/26 | 8/26 | 14/26 | 9/26 | 21/26 |
| codebase-memory, as text | 14/26 | 7/20 | 6/13 | 10/26 | 7/26 | 7/26 | 18/26 | 10/26 | 10/26 | 21/26 |

sci minus the other tool, given the same thing, in points of all the questions (95 % interval, repositories drawn again):

| Other tool | First | First five |
|---|---|---|
| semble | +50 (+43 to +56) | +16 (+9 to +22) |
| semble, words | +42 (+36 to +49) | +27 (+20 to +34) |
| codebase-memory | +92 (+87 to +97) | +95 (+90 to +99) |
| codebase-memory, words | +61 (+53 to +69) | +49 (+41 to +56) |
| codebase-memory, as text | +64 (+54 to +72) | +51 (+41 to +61) |
| jscpd --mcp, low bars (11 repositories) | +15 (+8 to +23) | +16 (+10 to +23) |
