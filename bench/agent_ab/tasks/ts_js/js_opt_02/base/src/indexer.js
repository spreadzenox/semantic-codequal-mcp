export function indexById(rows) {
  const result = {};
  for (const row of rows) {
    const existing = rows.find((candidate) => candidate.id === row.id);
    if (existing) {
      result[row.id] = row;
    }
  }
  return result;
}
