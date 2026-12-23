package dedupekit

type Item struct {
	ID   int
	Name string
}

// UniqueBy returns unique items in first-seen order using key to identify duplicates.
func UniqueBy(items []Item, key func(Item) int) []Item {
	result := make([]Item, 0, len(items))
	for i := range items {
		duplicate := false
		for j := range result {
			if key(items[i]) == key(result[j]) {
				duplicate = true
				break
			}
		}
		if !duplicate {
			result = append(result, items[i])
		}
	}
	return result
}
