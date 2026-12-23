Add `customer_search_pattern(term)` in `app/search.py`.

It must build a safe SQLite `LIKE ... ESCAPE '\'` contains-pattern using the existing search escaping rules: string input only, trim, reject empty input, escape `\`, `%` and `_`, and wrap with `%...%`. Existing helper behavior must remain unchanged.
