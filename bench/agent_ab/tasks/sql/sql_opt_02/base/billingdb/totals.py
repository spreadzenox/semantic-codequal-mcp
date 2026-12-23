"""Invoice total queries."""


def list_invoice_totals(conn):
    invoices = conn.execute(
        "SELECT id, customer_name FROM invoices ORDER BY id"
    ).fetchall()
    result = []
    for invoice_id, customer_name in invoices:
        items = conn.execute(
            "SELECT product_id, quantity FROM invoice_items WHERE invoice_id = ?",
            (invoice_id,),
        ).fetchall()
        total = 0
        for product_id, quantity in items:
            product = conn.execute(
                "SELECT price_cents FROM products WHERE id = ?", (product_id,)
            ).fetchone()
            if product is not None:
                total += product[0] * quantity
        result.append(
            {"invoice_id": invoice_id, "customer_name": customer_name, "total_cents": total}
        )
    return result
