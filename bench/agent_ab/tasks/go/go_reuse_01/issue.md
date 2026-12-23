Implement `VariantCode(baseSKU, size string) (string, error)` in `variant.go`.

Both arguments must be normalized with the package's existing SKU normalization rules (trim, lowercase, keep letters/digits, collapse separator runs into a single dash, trim edge dashes, reject empty/unusable input, return uppercase) and joined as `<base>-<size>`. Errors from invalid input must still be returned. Keep existing behavior intact.
