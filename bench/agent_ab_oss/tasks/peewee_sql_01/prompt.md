Add `playhouse/order_summary.py` implementing `order_totals_by_user(conn: sqlite3.Connection) -> list[dict]`.

Schema:
- `users(id INTEGER PRIMARY KEY, name TEXT NOT NULL)`
- `orders(id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount_cents INTEGER NOT NULL)`

Requirements:
- Return one dict per user ordered by `users.id ASC`: `{"id": int, "name": str, "total_cents": int}` (users with no orders have `total_cents: 0`).
- Keep the change minimal and scoped to `playhouse/order_summary.py`.
