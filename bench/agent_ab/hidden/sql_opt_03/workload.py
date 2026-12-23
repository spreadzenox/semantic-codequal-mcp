"""Hidden deterministic workload for support queue queries."""


def seed(conn):
    rows = []
    ticket_id = 1
    for tenant in range(1, 51):
        for index in range(100):
            status = "open" if index % 5 != 0 else "closed"
            rows.append(
                (ticket_id, tenant, status, f"2024-01-{(index % 28) + 1:02d}", f"ticket {ticket_id}")
            )
            ticket_id += 1
    conn.executemany(
        "INSERT INTO tickets (id, tenant_id, status, created_at, subject) VALUES (?, ?, ?, ?, ?)",
        rows,
    )


def run(conn):
    from supportdb.queue import list_recent_open_tickets
    total = 0
    for call_index in range(60):
        tenant = (call_index % 50) + 1
        total += len(list_recent_open_tickets(conn, tenant, limit=5))
    return total
