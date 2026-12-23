package groupkit

type Row struct {
	Category string
	Value    int
}

// CountByCategory returns counts keyed by category(row).
func CountByCategory(rows []Row, category func(Row) string) map[string]int {
	categories := make([]string, 0)
	for _, row := range rows {
		value := category(row)
		found := false
		for i := range categories {
			if categories[i] == value {
				found = true
				break
			}
		}
		if !found {
			categories = append(categories, value)
		}
	}
	counts := make(map[string]int, len(categories))
	for _, cat := range categories {
		total := 0
		for _, row := range rows {
			if category(row) == cat {
				total++
			}
		}
		counts[cat] = total
	}
	return counts
}
