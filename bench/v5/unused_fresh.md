# Unused code told by `sci audit`: one more count on repositories nobody used

Written on 30 December 2026, before the repositories were listed for it, before any copy and before any answer. The count before it,
of 150 findings by d5576dc2, was missed: one reader said 17 wrong (89 % right where 90 % is asked). Fifteen of the 17 are wrong in
the repositories too; their causes were mended, on what these findings showed. This count says whether that holds elsewhere.

- **Program**: the commit of v5 that holds the repairs, written below before the run. Nothing of what is judged is mended between the
  run and the last answer.
- **Repositories**: `pool5.jsonl`, made by the rule of agents.py (60 % of the commits signed by an agent, a licence, 40 commits or
  more), less every owner of an earlier pool, of the corpus and of the sealed list. In the order of sha256("unused-fresh:" + name).
  Nobody opens one of them before the answers are in.
- **Findings**: what `sci audit --limit 100 --json` says of the kind `unused`: four a repository at most, in an order made from its
  name, until there are 150. The last repository gives what is missing. One that cannot be copied or read, or that has none, is
  counted and said. Fewer than 150 in the whole pool: the count is made on what there is, 100 at least.
- **What a reader sees**: what the tool says, the code of its places (four at most), and every line of the repository where the name of
  each place is written, 25 a name at most, tests, settings and documents too. The reader before saw the code alone, and was wrong
  twice of 17 in the repositories. Neither the chance nor the version is shown.
- **Readers**: two families, neither of them told of the other: Claude Sonnet and Gemini Helium; Codex if one of them cannot. Each reads
  all the findings. An answer is `useful`, `minor` or `wrong`, with the words of `UNUSED` in useful.py. A finding without an answer is
  asked again once, then counts as wrong.
- **Bar**: right is `useful` or `minor`. **At least 90 % for each of the two readers**: 135 of 150. One under it, and the goal is missed.
  No answer is changed afterwards: what a reader got wrong is told beside the figure and does not move it.
- **Told beside, deciding nothing**: the share of `useful`; the interval at 95 % drawn by repository; the mean by repository; the two
  readers together (both say wrong, one says wrong); by language, where there are ten or more.
- **After the answers**: each finding that one reader calls wrong is looked for in its repository, and its cause is written here.

```
unused_fresh.py list <pool> <folder>        the repositories in their order, in <folder>/list.txt
unused_fresh.py items <name> <repository> <audit.json>      on the runner: the findings of one repository, one JSON a line
unused_fresh.py sheets <folder>             from <folder>/items/*.jsonl: ask/fresh-NN.txt for the readers, the key apart
unused_fresh.py score <folder>              from ask/answers/fresh-NN-<reader>.txt: the figures above
```

Program: 33360a75 (merge of 54c946b2 in v5).

## Result

None yet.
