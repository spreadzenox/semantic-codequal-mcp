Extend `list_products(conn)` in `catalogdb/products.py` with a keyword-only `include_category=False` option.

When `True`, each returned dict must also include `category_name` (the linked category name, or `None` when unlinked/missing). Default calls must keep returning the existing three-field dicts ordered by sku.
