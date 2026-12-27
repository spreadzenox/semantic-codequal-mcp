| Language | Repos | Files | 1. Crashes | Files read | Named as not read | Files without an unread zone | Damaged files: crashes | 2. Valid trees | Same twice | 3. Exact target | 4. Standard calls whose function is described | 5. First five, long | First five, short | First five, never read | 6. Rules | Model | Rules, told, by votes on the sealed half | 7. Compared with itself: run, two results at least | The same text, no more seen | 8. Places told by `sci slow` (with `--all`), not read | 9. Commands as expected |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Python | 20 | 3210 | 0 | 100.00 % | 0 | 99.6 % | 3211: 0, 1 slow | 100.00 % | yes | 88.3 % of 204,568 | 92.4 % | 100 % | 90 % | 26 of 26 | 0.662 | 0.819 | 0.73, 0.76 (80 pairs) | 64 % | 36 % | 0 (12) | 18 of 18 |
| TypeScript | 20 | 6125 | 0 | 100.00 % | 0 | 100.0 % | 6653: 0, 1 slow | 100.00 % | yes | 87.3 % of 264,465 | 82.9 % | 96 % | 82 % | 20 of 20 | 0.839 | 0.893 | 0.60, 0.70 (95 pairs) | 71 % | 29 % | 0 (19) | 18 of 18 |
| JavaScript | 20 | 3613 | 0 | 100.00 % | 1 | 99.9 % | 3696: 0 | 100.00 % | yes | 74.7 % of 167,533 | 88.8 % | 100 % | 98 % | 13 of 13 | 0.809 | 0.880 | not measured | 62 % | 38 % | 0 (10) | 18 of 18 |
| Go | 20 | 3699 | 0 | 100.00 % | 0 | 99.9 % | 4273: 0 | 100.00 % | yes | 94.5 % of 267,435 | 96.5 % | 90 % | 84 % | 22 of 26 | 0.685 | 0.857 | 0.61, 0.59 (42 pairs) | 68 % | 32 % | 0 (18) | 18 of 18 |
| Rust | 20 | 3597 | 0 | 100.00 % | 0 | 98.4 % | 3676: 0 | 100.00 % | yes | 92.4 % of 461,068 | 82.4 % | 94 % | 84 % | 26 of 26 | 0.564 | 0.817 | 0.51, 0.60 (75 pairs) | 61 % | 39 % | 0 (14) | 18 of 18 |
| C | 20 | 2757 | 0 | 100.00 % | 17 | 98.3 % | 2833: 0 | 100.00 % | yes | 98.7 % of 208,668 | 69.1 % | 100 % | 92 % | 26 of 26 | 0.733 | 0.862 | 0.48, 0.66 (100 pairs) | 65 % | 35 % | 0 (1) | 18 of 18 |
| C++ | 20 | 4492 | 0 | 100.00 % | 21 | 98.7 % | 4523: 0 | 100.00 % | yes | 90.6 % of 383,803 | 49.1 % | 100 % | 90 % | 26 of 26 | 0.794 | 0.881 | 0.48, 0.53 (152 pairs) | 49 % | 51 % | 0 (2) | 18 of 18 |
| C# | 20 | 5501 | 0 | 100.00 % | 4 | 100.0 % | 5540: 0, 2 slow | 100.00 % | yes | 91.4 % of 191,294 | 80.3 % | 96 % | 90 % | 26 of 26 | 0.760 | 0.850 | 0.77, 0.70 (51 pairs) | 58 % | 42 % | 4 (12) | 18 of 18 |
| Ruby | 20 | 7690 | 0 | 100.00 % | 0 | 99.9 % | 8336: 0 | 100.00 % | yes | 85.3 % of 381,649 | 88.1 % | 88 % | 78 % | 26 of 26 | 0.681 | 0.924 | 0.59, 0.57 (56 pairs) | 54 % | 46 % | 0 (2) | 18 of 18 |
| PHP | 20 | 3701 | 0 | 100.00 % | 0 | 99.7 % | 4382: 3, 2 slow | 100.00 % | yes | 94.9 % of 84,973 | 90.5 % | 92 % | 86 % | 24 of 24 | 0.750 | 0.880 | 0.58, 0.58 (47 pairs) | 61 % | 39 % | 0 (13) | 18 of 18 |

Columns 1 to 4 and 9: version 4.0.1. Columns 5 to 8: version 4.0.0; 4.0.1 only repairs the four stops that 4.0.0 had on these repositories, see "Version 4.0.1 against the published one" in `PROTOCOL.md`.

Twenty repositories per language, the ten that may be read while building and the ten that only the judge opens; each half apart in `contract.json`. Rules and verdicts: "The contract on twenty repositories" in `PROTOCOL.md`.

Column 4 in C++: what is not described is what the pack leaves out on purpose, because no agent needs to be told: constructors, `begin`, `end`, `size`, `push_back`, `c_str`.
In C it is mostly `assert`: 6,504 of the 8,189 calls whose function is not described.

Column 5: long and short questions are on the first half; "never read" are questions on other repositories, two a language and one in JavaScript, both lengths together. No question exists on the sealed half. In PHP two drafts of 26 are not counted, because sci read no function in them.

Column 6: rules and model on repositories left out of the training; then, on the sealed half, average precision of the rules and of the chance that sci tells, on pairs that two models voted on. JavaScript has too few of these.

Column 7: each function is compared with itself. The first figure counts those that were run and gave at least two different results, so that "same results" means something. For the others sci only says that the text is the same: too little was seen, or the function could not be run.

Column 8: no catalogue of the cost of library functions exists, so none was checked. `sci slow` runs a function on growing inputs and counts its work; the table below says what turns these counts into time, what is tested, and what was read of its output, in the last blind reading. The places told on these repositories were not read.

| Language | times of the basic operations | functions of the tests that must be told | alerts read blind | useful |
| --- | --- | --- | --- | --- |
| Python | measured on its runtime | 21 | 5 | 1 |
| TypeScript | those of JavaScript | 11 | 0 | 0 |
| JavaScript | measured on its runtime | 0 | 0 | 0 |
| Go | measured on its runtime | 5 | 0 | 0 |
| Rust | measured on its runtime | 4 | 0 | 0 |
| C | those of Rust | 0 | 0 | 0 |
| C++ | those of Rust | 2 | 0 | 0 |
| C# | measured on its runtime | 4 | 0 | 0 |
| Ruby | measured on its runtime | 7 | 5 | 3 |
| PHP | measured on its runtime | 8 | 8 | 0 |
