# The guard at 400 real commits: what it said, how long it took

Protocol: [PROTOCOL.md](PROTOCOL.md). Frozen program: commit `94ba058`, played on 28 December 2026. **It is seldom wrong for a commit
(7.5 useless alerts for 100), and only half of what it says is worth stopping for: it warns, it does not stop.**

## Repositories and commits

- 26 were drawn, in the order of the protocol, so that 20 would be left. One of the first 20 had 7 commits that count and was replaced by
  the next in the order. The answers for the other five were never opened: they can confirm a changed rule.
- 400 commits, 390 of them signed by an agent. sci failed on none.

## What it said

| | Ordinary | Strict |
|---|---|---|
| Alerts | 58 | 1 |
| Alerts for 100 commits | 14.5 | 0.25 |
| Commits stopped, of 400 | 41 | 1 |
| Alerts not shown, over three for one commit | 7 | 0 |

## What two readers said of it (Codex and Claude Sonnet)

| | Ordinary | Strict |
|---|---|---|
| `stop` for both | 28 of 58 (48 %) | 1 of 1 |
| `stop` for one at least | 39 of 58 (67 %) | 1 of 1 |
| False alerts for 100 commits | 7.5, between 3.8 and 11.8 | 0 |
| False for both readers, for 100 commits | 4.8 | 0 |
| Point 1, at most 1 false for 10 commits | met on this sample; the upper end is above 10 | met |
| Point 2, 60 % for both and 80 % for one | **missed** | one alert proves nothing |

By the protocol a guard that misses one of the two is not announced as reached. It is therefore documented as a warning, with a hook that never
refuses a commit; the exit code is still 1 for who wants more.

## Time, on a free runner, two repositories at once

| Files read | Median | Slowest |
|---|---|---|
| under 300 | 0.34 s | |
| 300 to 999 | 0.74 s | |
| 1,000 and more | 1.28 s | 9.7 s |
| all 400 | 0.49 s | 195 s |

90 % take less than 3.2 s; 71 of 400 take more than 2 s. **The target of 2 s is met by the usual commit, not by every one.** The slowest was a
file packed for a browser; such files are no longer read function by function (`5756a21`, after the measure; none of the 58 alerts was in
one). The next is one Rust file of 589 kB, 43 s under load and 10 s alone.

## Since the frozen program

The program that carries this file has a chance learnt again (`522ec27`) and no longer counts the tokens of the surrounding function for two
short ones inside it. Its alerts are not these 58, and the figures above are not its own. On the 270 commits it was tuned on it speaks as often as
before (28 alerts, 17 commits), and names another pair in 3 places.

## Again

`play.py` draws the commits and plays them; `verdict.py ask` writes what the readers get and `verdict.py score` counts their answers by the
rules of the protocol.
