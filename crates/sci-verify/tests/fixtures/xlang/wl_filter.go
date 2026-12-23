package xlang

func Keep(xs []int) []int {
	out := []int{}
	i := 0
	for i < len(xs) {
		if xs[i]%2 == 0 {
			out = append(out, xs[i])
		}
		i++
	}
	return out
}
