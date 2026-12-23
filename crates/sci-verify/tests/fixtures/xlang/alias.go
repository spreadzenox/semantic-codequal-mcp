package xlang

func Alias(xs []int) int {
	ys := xs
	ys[0] = 7
	return xs[0]
}
