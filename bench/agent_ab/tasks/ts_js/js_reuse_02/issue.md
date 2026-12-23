Add `tagSlug(label)` in `src/tags.js`.

It must normalize tag labels using the project's existing slug rules (string validation, trimming, lowercasing, diacritic removal with NFKD, collapsing non-alphanumeric runs to dashes, trimming dashes, rejecting empty/unusable input) and return the slug prefixed with `tag-`. Existing slug behavior must remain intact.
