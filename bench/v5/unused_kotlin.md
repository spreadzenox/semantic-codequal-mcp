# Unused code of Kotlin: the draw that was never made

Written on 29 December 2026, 23:26 UTC, before the list was made and before any copy. Kotlin speaks since 28 December on 39 of 40
answers that its own builder read right (38 for Claude Sonnet), on repositories whose faults had been looked at before. This is the first reading on others.

- **Program**: `8fd60c29` of v5, frozen. Nothing of what is judged is mended between the list and the answers.
- **Repositories**: the lines of pool3.jsonl whose language is Kotlin, less those that any list for unused code or for audits
  names (22 of 66), and what the check of the sealed lists refuses. None of the 44 left was ever run for unused code; 21 were
  opened by those who work on duplicates or on fixes. In the order of sha256("kotlin-unused:" + name).
- **Removals**: what `sci unused --patch --all` takes out of files of Kotlin (small pieces too, which are told with `--all` only), as trim/ask.py asks: 10 a repository at most, in
  the order of its hash. Repositories are taken in their order until there are 60; the last one gives what is missing. One without
  removals, that cannot be copied or read, stays in the count and is said. Those after the last are not opened.
- **Bar**: at least 90 % "should go", 54 of 60, for the first reader, then for a second of another maker if the first passes. "Cannot
  tell" counts against sci. The mean by repository is told beside it and decides nothing.
- Under the bar for either, Kotlin is told as doubtful until its causes are mended and another draw is made.

## Result

Written on 30 December 2026. 60 removals, read by two judges of different makers who saw neither the program nor each other.

| Judge | Should go | By repository |
|---|---|---|
| Claude Sonnet | 59 of 60 (98.3 %) | 97.0 % |
| Gemini Helium | 59 of 60 (98.3 %) | 97.0 % |

The bar of 90 % is held with both. They refuse the same removal: a public method of a callback that Python calls through
Chaquopy, `callback.isCancellationRequested()`, and that no Kotlin names. It was mended after the draw (such a method is told as
doubtful), so the figures above are those of the program without it.
