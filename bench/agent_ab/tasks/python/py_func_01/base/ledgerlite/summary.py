"""Ledger summary helpers."""


def summarize_transactions(transactions):
    """Summarize transaction dicts by currency.

    Each transaction has id, currency, amount_cents and status.
    The default behavior includes every transaction.
    """
    summary = {}
    for txn in transactions:
        currency = txn["currency"]
        bucket = summary.setdefault(currency, {"count": 0, "total_cents": 0})
        bucket["count"] += 1
        bucket["total_cents"] += txn["amount_cents"]
    return summary
