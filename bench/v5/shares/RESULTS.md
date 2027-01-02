# What sci announces, and what readers found

29 December 2026. Every place where sci tells a chance or a share, beside the answers that two readers (Codex and Claude
Sonnet, who did not see the figure) had already given on the current program or the nearest one. No answer was asked for
this. Shares are of readings; a range is at 95 % for one share.

| Where | Announced | Found | Read | Gap |
|---|---|---|---|---|
| `duplicates`, all it tells | 70 % | 69 % | 290 families, 22 repositories, both readers | 1 |
| … announced at 60 to 69 % | 65 % | 50 % (54 and 47) | 100 | **15** (6 to 24, by repository) |
| … announced at 70 to 79 % | 74 % | 82 % (85 and 78) | 158 | **8** (1 to 13) |
| … eight statements or more | 72 % | 81 % (73 to 88, by repository) | 145 | **9** |
| … fewer than eight | 68 % | 57 % (48 to 65, by repository) | 145 | **11** |
| `duplicates --all`, whole functions kept back | 38 % | 32 % (21 to 44) | 60, Sonnet | 6 |
| `check`, `find --code`, the hook: what they say to reuse | 55 % | 72 % (56 to 80, by repository) | 240 pairs, 20 histories, 205 by both | **17** |
| … on the last ten histories alone | 59 % | 40 % (26 to 56); 59 % counted by history | 35, Sonnet | up to 19 |
| `guard`, each item | 69 % | 58 % (66 and 50) | 58 warnings, both | **11** |
| `audit`, copies | 80 % | 79 % (84 and 75) | 67, both | 1 |
| `audit`, unused code | 91 % | 63 % (47 and 79) | 53, both | **28** |
| … of 16 lines or more, all that is an item since | 91 % | 75 % (71 and 79) | 34, both | **16** |
| `fix`, `prior` of a correction | 67 % | 74 % | 85 of the last two draws, 40 by both | **7** |
| … put at 90 % or more | 90 % | 66 % (16 of 19 and 11 of 22) | 22, four draws | **24** |
| … put at 40 to 49 % | 45 % | 66 % (19 of 26 and 24 of 39) | 39, four draws | **21** |
| Rules and data, `--all`: patterns, addresses, tables, constants | 70, 62, 58, 49 % | for Sonnet 65, 51, 42, 46 % on 327 with a second draw; no second reading by Codex | 327 | under 5 for the mean of both |
| Functions that may do a part, functions of libraries | the chance of the model | never read | 0 | not known |

On the next draw of `audit`, read by both with the program that tells these shares: copies 77 % (139 of 180) where it told 79, unused code 73 % (44 of 60)
where it told 75. It tells these since.

The mean was often right where its parts were not. The chances order duplicates and choose what is told; as figures for groups
they fail, and for corrections they say nothing: those put at 45 and at 90 % were accepted as often.

## What changed

Each answer now tells the share its kind was found to have ([`measured.rs`](../../../crates/sci-app/src/measured.rs)); the
chances stay inside, to order and to choose. No curve was drawn through these answers, which measure and never teach. The
kinds were not chosen on them: eight statements is the limit `sci audit` had already. So **nothing is announced at 90 %**: no kind
read reaches it.

What this costs: two families of one kind carry the same figure, although the surer one is still listed first.

## What it does not prove

- The new figures are those of the answers they come from. A fresh draw has to confirm them: with 145 families the range is
  7 to 9 points on each side, so "within 5 points" is not proven.
- Repositories differ more than kinds do: in `check`, the first ten histories gave 75 %, the last ten 40 %.
- For Java and Kotlin, 100 families of an earlier program gave 75 % (long) and 53 % (short), against 81 and 57 %.
- The unused code was true but for one line in the last draw, for one reader. The item that tells small pieces together was read by nobody: it has no figure.
