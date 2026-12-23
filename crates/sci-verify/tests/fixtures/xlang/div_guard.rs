pub fn quot(a: i64, b: i64) -> i64 {
    if a < 0 || b <= 0 {
        return -1;
    }
    a / b
}
