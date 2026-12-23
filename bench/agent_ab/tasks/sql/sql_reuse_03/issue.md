Add `inventory_date_filter(start, end)` in `app/stock_report.py`.

Return the `(clause, params)` pair for the `created_at` column using the existing date-range clause builder rules: ISO day strings only, start <= end, and parameterized `created_at >= ? AND created_at <= ?`. Existing filter behavior must stay unchanged.
