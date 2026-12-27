package conformance

func sum_positive(values []int) int {
	total := 0
	for _, value := range values {
		if value > 0 {
			total += value
		}
	}
	return total
}

func find_index(values []int, wanted int) int {
	index := 0
	for index < len(values) {
		if values[index] == wanted {
			return index
		}
		index++
	}
	return -1
}

func classify(score int) string {
	if score >= 90 {
		return "high"
	} else if score >= 50 {
		return "middle"
	} else {
		return "low"
	}
}

func has_duplicate(values []*Item) bool {
	for _, left := range values {
		for _, right := range values {
			if left != right && *left == *right {
				return true
			}
		}
	}
	return false
}

func join_names(users []User, separator string) string {
	names := []string{}
	for _, user := range users {
		names = append(names, user.name)
	}
	return strings.Join(names, separator)
}

func read_or_default(path string, default_ string) string {
	content, err := load(path)
	if err != nil {
		return default_
	}
	return content
}

func clamp(value int, low int, high int) int {
	if value < low {
		return low
	} else if value > high {
		return high
	} else {
		return value
	}
}

func apply_twice(callback func(int) int, value int) int {
	first := callback(value)
	second := callback(first)
	return second
}
