package xlang

func Positives(xs []int) []int {
	out := make([]int, 0)
	for _, x := range xs {
		if x > 0 {
			ys := append(out, x)
			_ = ys
		}
	}
	return out
}
