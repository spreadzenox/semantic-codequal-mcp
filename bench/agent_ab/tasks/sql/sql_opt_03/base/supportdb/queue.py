"""Support queue queries."""


def list_recent_open_tickets(conn, tenant_id, limit=20):
    rows = conn.execute(
        """
        SELECT id, subject, created_at
        FROM tickets
        WHERE tenant_id = ? AND status = 'open'
        ORDER BY created_at DESC
        LIMIT ?
        """,
        (tenant_id, limit),
    ).fetchall()
    return [{"id": row[0], "subject": row[1], "created_at": row[2]} for row in rows]
