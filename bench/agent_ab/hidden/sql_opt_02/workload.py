"""Hidden deterministic workload for invoice totals."""


def seed(conn):
    products = [(i, f"SKU-{i}", 100 + (i % 500)) for i in range(1, 2001)]
    conn.executemany("INSERT INTO products (id, sku, price_cents) VALUES (?, ?, ?)", products)
    invoices = [(i, f"Customer {i}", f"2024-01-{(i % 28) + 1:02d}") for i in range(1, 201)]
    conn.executemany(
        "INSERT INTO invoices (id, customer_name, issued_on) VALUES (?, ?, ?)", invoices
    )
    items = []
    item_id = 1
    for invoice_id in range(1, 201):
        for offset in range(3):
            product_id = ((invoice_id * 7 + offset * 11) % 1500) + 1
            items.append((item_id, invoice_id, product_id, 1 + offset))
            item_id += 1
    conn.executemany(
        "INSERT INTO invoice_items (id, invoice_id, product_id, quantity) VALUES (?, ?, ?, ?)",
        items,
    )


def run(conn):
    from billingdb.totals import list_invoice_totals
    return len(list_invoice_totals(conn))
