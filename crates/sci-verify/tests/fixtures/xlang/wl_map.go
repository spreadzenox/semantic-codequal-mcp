package xlang

func Scale(xs []int) []int {
	out := []int{}
	i := 0
	for i < len(xs) {
		out = append(out, xs[i]*3-1)
		i++
	}
	return out
}
