package xlang

func Count(xs []int, k int) int {
	n := 0
	i := 0
	for i < len(xs) {
		if xs[i] > k {
			n++
		}
		i++
	}
	return n
}
