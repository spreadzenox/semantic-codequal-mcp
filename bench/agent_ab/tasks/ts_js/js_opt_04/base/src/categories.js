export function countByCategory(rows) {
  const categories = [];
  for (const row of rows) {
    if (!categories.includes(row.category)) {
      categories.push(row.category);
    }
  }
  const counts = {};
  for (const category of categories) {
    let total = 0;
    for (const row of rows) {
      if (row.category === category) total += 1;
    }
    counts[category] = total;
  }
  return counts;
}
