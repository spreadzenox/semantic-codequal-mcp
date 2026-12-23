package xlang

func Clamp(x int, flip bool) int {
	y := x * 3
	if flip {
		y = -y
	}
	if y > 100 {
		return 100
	}
	return y
}
