package xlang

func Total(xs []int) int {
	acc := 0
	for _, x := range xs {
		acc += x * 2
	}
	return acc
}
