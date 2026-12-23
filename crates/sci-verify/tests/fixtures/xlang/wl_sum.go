package xlang

func Total(xs []int) int {
	acc := 0
	i := 0
	for i < len(xs) {
		acc += xs[i] * 2
		i += 1
	}
	return acc
}
