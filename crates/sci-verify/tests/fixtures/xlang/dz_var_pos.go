package xlang

func Divides(a int, d int) bool {
	if d <= 0 {
		return false
	}
	return a%d != 0 == false
}
