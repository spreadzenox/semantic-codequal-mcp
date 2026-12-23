package xlang

func Guard(a int, b int, flag bool) bool {
	if flag && a != b {
		return true
	}
	return a >= b && b != 3
}
