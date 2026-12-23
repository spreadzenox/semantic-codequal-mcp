"""Warehouse stock level queries."""


def list_stock_levels(conn, warehouse_id):
    rows = conn.execute(
        """
        SELECT id, sku, quantity
        FROM stock_items
        WHERE warehouse_id = ?
        ORDER BY sku
        """,
        (warehouse_id,),
    ).fetchall()
    return [{"id": row[0], "sku": row[1], "quantity": row[2]} for row in rows]
