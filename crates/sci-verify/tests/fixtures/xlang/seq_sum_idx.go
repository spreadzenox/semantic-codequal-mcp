package xlang

func Total(xs []int) int {
	var acc int
	for i := 0; i < len(xs); i++ {
		acc += xs[i] + xs[i]
	}
	return acc
}
