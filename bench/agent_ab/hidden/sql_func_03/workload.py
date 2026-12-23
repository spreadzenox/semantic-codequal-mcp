"""Hidden deterministic workload for customer invoices."""


def seed(conn):
    rows = []
    invoice_id = 1
    for customer in range(1, 101):
        for offset in range(40):
            currency = "USD" if offset % 2 == 0 else "EUR"
            rows.append((invoice_id, customer, 100 + offset, currency, "2024-01-01"))
            invoice_id += 1
    conn.executemany(
        "INSERT INTO invoices (id, customer_id, amount_cents, currency, issued_on) VALUES (?, ?, ?, ?, ?)",
        rows,
    )


def run(conn):
    from currencydb.invoices import list_invoices
    return len(list_invoices(conn, 33))
