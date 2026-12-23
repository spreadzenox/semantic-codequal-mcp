export function summarizeTransactions(transactions) {
  const summary = {};
  for (const txn of transactions) {
    const bucket = summary[txn.currency] || { count: 0, totalCents: 0 };
    bucket.count += 1;
    bucket.totalCents += txn.amountCents;
    summary[txn.currency] = bucket;
  }
  return summary;
}
