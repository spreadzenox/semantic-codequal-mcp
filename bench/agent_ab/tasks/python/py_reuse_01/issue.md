The catalog importer needs a `variant_code(base_sku, size)` function in `catalog/variants.py`, exported from `catalog`.

Both arguments must follow the catalog's existing SKU normalization rules: accept only strings, trim surrounding whitespace, lowercase, keep alphanumeric characters, collapse runs of separators (`-`, `_`, `/`, `.`, spaces) into a single dash, trim edge dashes, reject empty or unusable input, and return the result in uppercase. The result is `<normalized base>-<normalized size>`.

Add tests covering the new function in the existing test suite and keep the existing behavior intact.
