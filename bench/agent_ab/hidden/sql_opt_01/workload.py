"""Hidden deterministic workload for order summaries."""


def seed(conn):
    customers = [(i, f"Customer {i}", "basic") for i in range(1, 3001)]
    conn.executemany("INSERT INTO customers (id, name, tier) VALUES (?, ?, ?)", customers)
    orders = []
    for i in range(1, 301):
        customer_id = ((i * 17) % 3000) + 1
        orders.append((i, customer_id, 1000 + i, f"2024-01-{(i % 28) + 1:02d}"))
    conn.executemany(
        "INSERT INTO orders (id, customer_id, total_cents, created_at) VALUES (?, ?, ?, ?)",
        orders,
    )


def run(conn):
    from shopdb.reports import list_order_summaries
    return len(list_order_summaries(conn))
