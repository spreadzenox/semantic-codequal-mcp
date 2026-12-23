"""Customer order history queries."""


def list_customer_orders(conn, customer_id):
    rows = conn.execute(
        "SELECT id, status, total_cents FROM orders WHERE customer_id = ? ORDER BY id",
        (customer_id,),
    ).fetchall()
    return [
        {"id": row[0], "status": row[1], "total_cents": row[2]}
        for row in rows
    ]
