package xlang

func Positives(xs []int) []int {
	var out []int
	for i := len(xs) - 1; i >= 0; i-- {
		if xs[i] > 0 {
			out = append(out, xs[i])
		}
	}
	return out
}
