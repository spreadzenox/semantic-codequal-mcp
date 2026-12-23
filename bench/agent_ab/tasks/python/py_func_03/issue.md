Extend `parse_filters` in `querylang/parser.py` to support double-quoted values.

Inside double quotes, commas and `=` are literal, and `\"` represents an escaped quote. The outer quotes are removed from the stored value. Unterminated quotes and malformed entries must still raise `ValueError`. Existing unquoted parsing behavior must remain unchanged.
