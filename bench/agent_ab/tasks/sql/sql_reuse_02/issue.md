Add `audit_page_bounds(page, page_size)` in `app/audit.py`.

It must validate and compute `(limit, offset)` using the existing pagination rules with `max_page_size=200`: integers only (reject bool), page >= 1, page_size in 1..max, limit=page_size, offset=(page-1)*page_size. Existing pagination behavior must stay intact.
