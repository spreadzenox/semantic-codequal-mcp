| Tool | Given | Long: first | first 5 | anywhere | Short: first | first 5 | anywhere | Asked | Failed | Places per answer |
|---|---|---|---|---|---|---|---|---|---|---|
| sci | draft | 299/342 | 325/342 | 325/342 | 225/341 | 302/341 | 302/341 | 683 | 0 | 5 |
| sci, words | sentence | 299/342 | 322/342 | 322/342 | 223/341 | 300/341 | 300/341 | 683 | 0 | 5 |
| semble | draft | 152/342 | 265/342 | 296/342 | 101/341 | 202/341 | 244/341 | 683 | 0 | 20 |
| semble, words | sentence | 144/342 | 258/342 | 279/342 | 100/341 | 194/341 | 214/341 | 683 | 0 | 20 |
| jscpd --mcp | draft | 152/342 | 158/342 | 159/342 | 70/341 | 73/341 | 73/341 | 683 | 0 | 0 |
| jscpd --mcp, low bars | draft | 221/342 | 238/342 | 239/342 | 141/341 | 149/341 | 150/341 | 683 | 0 | 1 |
| semgrep | draft | 0/342 | 0/342 | 0/342 | 0/341 | 0/341 | 0/341 | 683 | 0 | 0 |
| semgrep, control | draft, exact copy | 272/342 | 281/342 | 287/342 | 271/341 | 280/341 | 286/341 | 683 | 0 | 1 |

The same on 14 repositories, two a language, where every tool ran:

| Tool | Given | Long: first | first 5 | anywhere | Short: first | first 5 | anywhere | Asked | Failed | Places per answer |
|---|---|---|---|---|---|---|---|---|---|---|
| sci | draft | 72/83 | 81/83 | 81/83 | 49/86 | 74/86 | 74/86 | 169 | 0 | 5 |
| sci, words | sentence | 73/83 | 79/83 | 79/83 | 55/86 | 79/86 | 79/86 | 169 | 0 | 5 |
| semble | draft | 34/83 | 66/83 | 71/83 | 23/86 | 47/86 | 58/86 | 169 | 0 | 20 |
| semble, words | sentence | 36/83 | 62/83 | 67/83 | 22/86 | 46/86 | 52/86 | 169 | 0 | 20 |
| jscpd --mcp | draft | 33/83 | 33/83 | 33/83 | 17/86 | 17/86 | 17/86 | 169 | 0 | 0 |
| jscpd --mcp, low bars | draft | 53/83 | 56/83 | 56/83 | 39/86 | 39/86 | 39/86 | 169 | 0 | 1 |
| codebase-memory | draft | 0/83 | 0/83 | 7/83 | 0/86 | 2/86 | 6/86 | 169 | 0 | 20 |
| codebase-memory, words | sentence | 8/83 | 21/83 | 32/83 | 13/86 | 26/86 | 45/86 | 169 | 0 | 20 |
| codebase-memory, keywords | sentence | 1/83 | 2/83 | 8/83 | 0/86 | 0/86 | 3/86 | 169 | 0 | 20 |
| codebase-memory, few words | draft | 0/83 | 1/83 | 5/83 | 1/86 | 1/86 | 3/86 | 169 | 0 | 20 |
| codebase-memory, as text | draft | 7/83 | 21/83 | 32/83 | 4/86 | 10/86 | 28/86 | 169 | 0 | 20 |
| semgrep | draft | 0/83 | 0/83 | 0/83 | 0/86 | 0/86 | 0/86 | 169 | 0 | 0 |
| semgrep, control | draft, exact copy | 66/83 | 68/83 | 68/83 | 69/86 | 71/86 | 71/86 | 169 | 0 | 1 |
| jscpd | draft, in a file | 6/83 | 6/83 | 6/83 | 0/86 | 0/86 | 0/86 | 169 | 0 | 0 |
| PMD CPD | draft, in a file | 0/83 | 0/83 | 0/83 | 0/86 | 0/86 | 0/86 | 169 | 0 | 0 |
| dupehound | draft, in a file | 0/83 | 0/83 | 0/83 | 0/86 | 0/86 | 0/86 | 169 | 0 | 0 |
| fossil | draft, in a file | 1/83 | 1/83 | 1/83 | 0/86 | 0/86 | 0/86 | 169 | 0 | 0 |
| codebase-memory, similar | draft, in a file | 1/83 | 1/83 | 1/83 | 0/86 | 0/86 | 0/86 | 169 | 0 | 0 |
| jscpd, control | draft, exact copy, in a file | 75/83 | 80/83 | 81/83 | 78/86 | 83/86 | 84/86 | 169 | 0 | 1 |
| PMD CPD, control | draft, exact copy, in a file | 81/83 | 82/83 | 82/83 | 82/86 | 83/86 | 83/86 | 169 | 0 | 1 |
| dupehound, control | draft, exact copy, in a file | 75/83 | 75/83 | 75/83 | 78/86 | 78/86 | 78/86 | 169 | 0 | 1 |
| fossil, control | draft, exact copy, in a file | 51/83 | 54/83 | 55/83 | 49/86 | 56/86 | 57/86 | 169 | 0 | 1 |
| codebase-memory, similar, control | draft, exact copy, in a file | 68/83 | 74/83 | 74/83 | 69/86 | 75/86 | 75/86 | 169 | 0 | 1 |

Cells are counts: originals found / questions asked. Asked: all the questions; Failed: those the tool could not read or answer.
Versions: jscpd 5.4.4 (17 December 2026), PMD CPD 7.30.0 (27 November 2026), dupehound 0.1.2 (21 June 2026), fossil 0.1.8 (9 April 2026), codebase-memory 0.13.0 (9 December 2026), semble 0.9.2 (15 December 2026), semgrep 1.190.0 (17 December 2026).
