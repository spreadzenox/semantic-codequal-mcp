pub fn divides(a: i64, d: i64) -> bool {
    if d == 0 {
        return false;
    }
    a % d == 0
}
