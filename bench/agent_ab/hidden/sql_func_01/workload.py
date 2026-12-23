"""Hidden deterministic workload for customer order history."""


def seed(conn):
    rows = []
    order_id = 1
    for customer in range(1, 101):
        for offset in range(30):
            status = "cancelled" if offset % 7 == 0 else "paid"
            rows.append((order_id, customer, status, 100 + offset))
            order_id += 1
    conn.executemany(
        "INSERT INTO orders (id, customer_id, status, total_cents) VALUES (?, ?, ?, ?)",
        rows,
    )


def run(conn):
    from orderdb.history import list_customer_orders
    return len(list_customer_orders(conn, 42))
