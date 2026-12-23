"""Hidden deterministic workload for customer totals."""


def seed(conn):
    customers = [(i, f"Customer {i}", "region") for i in range(1, 201)]
    conn.executemany(
        "INSERT INTO customers (id, name, region) VALUES (?, ?, ?)", customers
    )
    orders = []
    for i in range(1, 3001):
        customer_id = ((i * 13) % 200) + 1
        orders.append((i, customer_id, 100 + (i % 900)))
    conn.executemany(
        "INSERT INTO orders (id, customer_id, total_cents) VALUES (?, ?, ?)", orders
    )


def run(conn):
    from analyticsdb.margins import customer_totals
    return len(customer_totals(conn))
