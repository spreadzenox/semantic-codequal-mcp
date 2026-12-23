"""Product catalog queries."""


def list_products(conn):
    rows = conn.execute(
        "SELECT id, sku, name, category_id FROM products ORDER BY sku"
    ).fetchall()
    return [{"id": row[0], "sku": row[1], "name": row[2]} for row in rows]
