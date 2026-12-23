package recordindex

type Row struct {
	ID   int
	Name string
}

// IndexRows maps id(row) to the last row with that id.
func IndexRows(rows []Row, id func(Row) int) map[int]Row {
	result := make(map[int]Row, len(rows))
	for i := range rows {
		last := rows[i]
		for j := i + 1; j < len(rows); j++ {
			if id(rows[j]) == id(rows[i]) {
				last = rows[j]
			}
		}
		result[id(rows[i])] = last
	}
	return result
}
