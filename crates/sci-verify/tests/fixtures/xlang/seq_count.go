package xlang

func Count(xs []int, k int) int {
	n := 0
	for _, x := range xs {
		if !(x > k) {
			continue
		}
		n++
	}
	return n
}
