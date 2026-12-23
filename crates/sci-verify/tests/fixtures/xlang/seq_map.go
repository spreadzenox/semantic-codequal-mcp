package xlang

func Magnitudes(xs []int) []int {
	var out []int
	for _, x := range xs {
		if x < 0 {
			out = append(out, -x*3-1)
		} else {
			out = append(out, x*3-1)
		}
	}
	return out
}
