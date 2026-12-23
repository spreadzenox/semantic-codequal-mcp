"""Customer margin queries."""


def customer_totals(conn):
    customers = conn.execute(
        "SELECT id, name FROM customers ORDER BY id"
    ).fetchall()
    result = []
    for customer_id, name in customers:
        row = conn.execute(
            "SELECT COALESCE(SUM(total_cents), 0) FROM orders WHERE customer_id = ?",
            (customer_id,),
        ).fetchone()
        result.append({"customer_id": customer_id, "name": name, "total_cents": row[0]})
    return result
