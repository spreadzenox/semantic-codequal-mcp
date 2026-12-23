package xlang

func Positives(xs []int) []int {
	out := []int{}
	for _, x := range xs {
		if x > 0 {
			out = append(out, x)
		}
	}
	return out
}
