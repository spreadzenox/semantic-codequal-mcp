"""Order summary queries."""


def list_order_summaries(conn):
    rows = conn.execute(
        "SELECT id, customer_id, total_cents FROM orders ORDER BY id"
    ).fetchall()
    summaries = []
    for order_id, customer_id, total_cents in rows:
        customer = conn.execute(
            "SELECT name FROM customers WHERE id = ?", (customer_id,)
        ).fetchone()
        name = customer[0] if customer is not None else "unknown"
        summaries.append(
            {"order_id": order_id, "customer_name": name, "total_cents": total_cents}
        )
    return summaries
