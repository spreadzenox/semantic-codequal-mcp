package xlang

func Ceilish(x int) int {
	if !(x >= 0) {
		return 0
	}
	acc := x/3 + 7/3
	if x%3+7%3 >= 3 {
		acc += 1
	}
	return acc
}
