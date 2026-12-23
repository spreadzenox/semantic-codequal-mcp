package xlang

func Total(xs []int) int {
	acc := 0
	for i := 0; i < len(xs); i += 2 {
		acc += xs[i] * 2
	}
	return acc
}
