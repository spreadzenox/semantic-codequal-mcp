"""Customer invoice queries."""


def list_invoices(conn, customer_id):
    rows = conn.execute(
        "SELECT id, amount_cents, currency, issued_on FROM invoices "
        "WHERE customer_id = ? ORDER BY id",
        (customer_id,),
    ).fetchall()
    return [
        {"id": row[0], "amount_cents": row[1], "currency": row[2], "issued_on": row[3]}
        for row in rows
    ]
