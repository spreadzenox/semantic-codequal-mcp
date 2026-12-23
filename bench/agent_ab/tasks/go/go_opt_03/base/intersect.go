package intersectkit

type Code struct {
	Value int
	Label string
}

// CommonCodes returns unique codes from left present in right, preserving left order.
func CommonCodes(left []Code, right []Code, key func(Code) int) []Code {
	result := make([]Code, 0)
	for i := range left {
		present := false
		for j := range right {
			if key(left[i]) == key(right[j]) {
				present = true
				break
			}
		}
		if !present {
			continue
		}
		duplicate := false
		for k := range result {
			if key(result[k]) == key(left[i]) {
				duplicate = true
				break
			}
		}
		if !duplicate {
			result = append(result, left[i])
		}
	}
	return result
}
