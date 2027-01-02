# The order of `sci audit`: what was written before looking

Written before any verdict was set beside a formula.

What each thing found gives: `chance` (what its source says), `lines` (what goes, or has to be kept equal by hand) and
`ready` (a correction is written).

`lines` is: copied code, the statements that would go; rules and data, the entries shared times the places but one;
unused code, its lines; slow code has no lines and is put beside the others by hand (not in this comparison: too few verdicts).

| | formula |
|---|---|
| A, the first idea | chance × lines × (1 when a correction is ready, 0.5 otherwise) |
| A', the same with less weight on size | chance × ln(1 + lines) × the same |
| B | chance only |
| C | lines only |

Judged answers: groups drawn at random in 104 repositories, at most six of a repository and a source, two judges of two families.
"Useful" is useful for both.

1. **Main measure**: inside a repository, sources mixed, how often a useful one comes before one that is not (ties count half).
2. **The first ones**: the share of useful ones in the first third of each repository's judged groups.
3. **What it brings**: lines of the useful ones in that first third, out of all lines of useful ones.

Interval: repositories drawn again 2 000 times. The simplest (C and B before A' before A) is kept unless a longer one is better on
measure 1 with an interval above zero, or equal there and better on measure 3 with an interval above zero.

The least chance to be told at all is chosen apart: the lowest at which at least 80 % are useful for one judge at least and 60 % for
both, on at least 30 groups; when no chance does it, the best one is taken and said.

## What came out (28 December, after the above)

400 groups of 91 repositories, 200 of copied code and 200 of rules and data; 43 % useful for both judges, 67 % for one at least.

| | order | first third | lines brought |
|---|---|---|---|
| A, chance × lines | 0.58 | 0.46 | 0.74 |
| A', chance × ln lines | 0.61 | 0.51 | 0.74 |
| B, chance | 0.60 | 0.48 | 0.53 |
| **C, lines** | 0.59 | 0.46 | 0.74 |

None is better than another on the main measure. C brings more than B (interval of the difference +0.10 to +0.34), and A and A' bring
no more than C: C is kept. Among groups told at 70 % or more, the only ones the list holds, C is above A' (order 0.53 against 0.46,
difference 0.03 to 0.13) and above B (0.37). `ready` was not known for these groups: the corrections change every day, and are not in the order.

Least chance: copied code passes from 0.70 on (116 groups, 61 % for both, 80 % for one). Rules and data pass at no chance: 40 % and
62 % from 0.50, 42 % and 61 % from 0.70, 35 % and 60 % from 0.75. No part of them passes either: by kind (tables without a difference do best, 68 % and 77 %, 31 groups, and only
13 of them at 0.70), by number of places, by number of values. They are out of the list, and `--all` gives them, until their team's next
version is judged: one word in `audit/sources.rs`.

Lines are then counted on the page, not in statements: the lines of all places but the longest. For copied code told at 70 % this orders
better than statements (0.68 against 0.50, looked at after the choice, so to be confirmed).
