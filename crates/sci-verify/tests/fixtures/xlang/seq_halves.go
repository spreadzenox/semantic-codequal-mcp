package xlang

func Halves(xs []int) []int {
	out := []int{}
	for _, x := range xs {
		if x > 0 {
			out = append(out, x/2)
		}
	}
	return out
}
