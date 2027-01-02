# The third draw

Made on 2 January 2027. The second one is in [`FRESH2.md`](FRESH2.md): **not held**, four bands of five within 5 points, the copies and the unused code of `audit` in large lists 5.6 under. This one: **not held** either, four of five, the same band 9.8 under.

## What was tested

Figures taken from the first two draws together: the share measured of each kind, nothing fitted, no pull towards the kind. A figure of the program changed if it was more than 5 points off.

Repositories that neither draw had opened, from the same pools, in the order of `sha256("chance15c:" + owner/name)`: 595, of which 594 could be read. More Swift and Kotlin than before. Program `c2a40cba`. Items at random (seed 35), 150 of each kind,
two at most of a repository, five for unused code, three for `check` and `guard`. Rule, scripts, figures and order were written and hashed before the draw.

**Bar**: each of five bands within 5 points of what is told. A band is the mean of its kinds.

**Readers**: Gemini Helium reads all 900, Codex 60. Sonnet, who had read the first two draws, does not read this one. Gemini is brought to the scale of [`FRESH.md`](FRESH.md) by an offset for each kind, the plain difference between it and the two others on the items of the first draws that both had read.
This offset is known to a few points only: if every figure had been exactly right, the five bands would all have been held 61 times in 100.

## What was found

| band | found less told | 95 % interval | |
|---|---|---|---|
| worth it: short copies, `guard` | +2.8 | −3.9 to +9.3 | within 5 |
| worth it: long copies, `check` | −1.9 | −9.0 to +5.6 | within 5 |
| worth it: `audit`, projects with 50 copies or more | **−9.8** | −16.2 to −3.3 | **missed** |
| true: copies, `check` | +0.5 | −0.6 to +1.1 | within 5 |
| true: unused code, `guard` | −0.4 | −3.4 to +2.4 | within 5 |

| kind | told, true / worth it | found | |
|---|---|---|---|
| `audit`, copies | 99 / 82 | 99.9 / 71.4 | wrong, more than 10 under |
| `audit`, unused code | 97 / 84 | 98.5 / 74.9 | 9 under |
| `duplicates`, long | 99 / 69 | 97.2 / 74.9 | 6 over |
| `duplicates`, short | 99 / 53 | 99.1 / 49.4 | 4 under |
| `check` | 97 / 61 | 100.0 / 51.3 | 10 under |
| `guard` | 86 / 51 | 83.7 / 60.1 | 9 over |

Two bands are held only because their two kinds are off in opposite directions. The rule of this draw had put the fall of `audit` in the second one down to luck. It came again: the 84 was too high.

## The three draws

Share worth a change, then share that is true, each draw on the scale of `FRESH.md`. "Together" counts every answer once.

| kind, by copies told of the project | first | second | third | together | answers |
|---|---|---|---|---|---|
| `audit` copies, under 50 | 73 / 100 | 85 / 100 | not drawn | 79.1 / 99.8 | 137 |
| `audit` copies, 50 or more | 86 / 99 | 76 / 100 | 72 / 100 | 77.1 / 99.6 | 303 |
| `audit` unused, under 50 | 62 / 81 | 81 / 98 | not drawn | 66.5 / 85.4 | 99 |
| `audit` unused, 50 or more | 87 / 96 | 81 / 98 | 75 / 98 | 79.4 / 97.6 | 295 |
| `duplicates` long, under 15 | 59 / 100 | 68 / 98 | not drawn | 63.6 / 98.7 | 94 |
| `duplicates` long, 15 or more | 71 / 99 | 66 / 98 | 75 / 97 | 71.2 / 97.9 | 356 |
| `duplicates` short, under 15 | 49 / 100 | 45 / 100 | not drawn | 47.3 / 99.5 | 124 |
| `duplicates` short, 15 to 49 | 52 / 98 | 50 / 98 | 50 / 100 | 50.6 / 98.9 | 197 |
| `duplicates` short, 50 or more | 64 / 100 | 46 / 97 | 48 / 98 | 52.2 / 98.3 | 189 |
| `guard` | 48 / 88 | 51 / 83 | 60 / 83 | 52.7 / 84.8 | 480 |
| `check` | 65 / 97 | 58 / 96 | 51 / 100 | 57.8 / 97.8 | 420 |
| `unused`, safe to remove | 87 / 87 | 84 / 84 | not drawn | 85.2 / 85.2 | 300 |

The first two columns count the mean of Sonnet and of Codex by its table; the third, Gemini and its offset, which here also counts the 60 answers of Codex in this draw: this is why it can differ by a point from the table above.
What is told from now on is the column "together", rounded, and today's figure where it is within 3 points. The three draws differ by up to 19 points for one kind: each figure is the mean of repositories that are not alike, and another set of them can give another one.
Whether these hold on other repositories is not known: a fourth draw is to say it.
