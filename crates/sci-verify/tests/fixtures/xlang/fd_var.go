package xlang

func Ceilish(x int, k int, d int) int {
	if x < 0 || k < 0 || d <= 0 {
		return 0
	}
	acc := x/d + k/d
	if x%d+k%d >= d {
		acc++
	}
	return acc
}
