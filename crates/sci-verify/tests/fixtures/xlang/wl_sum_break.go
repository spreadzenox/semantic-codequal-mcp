package xlang

func Total(xs []int) int {
	acc := 0
	i := 0
	for i < len(xs) {
		if xs[i] < 0 {
			break
		}
		acc += xs[i] * 2
		i++
	}
	return acc
}
