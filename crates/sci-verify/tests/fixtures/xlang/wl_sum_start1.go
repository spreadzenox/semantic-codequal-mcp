package xlang

func Total(xs []int) int {
	acc := 0
	i := 1
	for i < len(xs) {
		acc += xs[i] * 2
		i++
	}
	return acc
}
