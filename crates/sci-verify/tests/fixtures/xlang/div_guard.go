package xlang

func Quot(a int, b int) int {
	if a < 0 || b <= 0 {
		return -1
	}
	return a / b
}
