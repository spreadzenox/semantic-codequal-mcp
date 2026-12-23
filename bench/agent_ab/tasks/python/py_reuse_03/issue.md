Implement `reading_time_seconds(text)` in `textkit/readability.py` for the content pipeline.

Count words using the project's existing word-tokenization rules (lowercase, tokens of at least two characters from `[A-Za-z0-9']+`, apostrophes trimmed at edges, non-string input rejected). Return the reading time in whole seconds, rounded from `word_count / 200`, with a minimum of 1 second.

Export the function from `textkit` and keep existing tests passing.
