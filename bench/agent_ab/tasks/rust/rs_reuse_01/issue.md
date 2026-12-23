Implement `variant_code(base_sku, size)` in `src/variants.rs`.

Both arguments must follow the crate's existing SKU normalization rules (trim, lowercase, keep alphanumerics, collapse separator runs into single dashes, trim edge dashes, reject empty/unusable input, uppercase result) and be joined with `-`. Existing SKU behavior must remain unchanged.
