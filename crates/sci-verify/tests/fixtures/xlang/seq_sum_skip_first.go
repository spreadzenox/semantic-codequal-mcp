package xlang

func Total(xs []int) int {
	acc := 0
	for i := 1; i < len(xs); i++ {
		acc += xs[i] * 2
	}
	return acc
}
