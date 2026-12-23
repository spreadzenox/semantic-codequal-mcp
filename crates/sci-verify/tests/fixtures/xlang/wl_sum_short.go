package xlang

func Total(xs []int) int {
	acc := 0
	i := 0
	for i < len(xs)-1 {
		acc += xs[i] * 2
		i++
	}
	return acc
}
