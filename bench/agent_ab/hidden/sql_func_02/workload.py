"""Hidden deterministic workload for warehouse stock levels."""


def seed(conn):
    rows = []
    item_id = 1
    for warehouse in range(1, 21):
        for index in range(200):
            quantity = 0 if index % 10 == 0 else 1 + (index % 40)
            rows.append((item_id, warehouse, f"SKU-{index:04d}", quantity))
            item_id += 1
    conn.executemany(
        "INSERT INTO stock_items (id, warehouse_id, sku, quantity) VALUES (?, ?, ?, ?)",
        rows,
    )


def run(conn):
    from stockdb.levels import list_stock_levels
    return len(list_stock_levels(conn, 7))
