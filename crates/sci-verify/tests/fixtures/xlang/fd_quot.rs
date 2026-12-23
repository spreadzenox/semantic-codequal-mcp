pub fn ceilish(x: i64) -> i64 {
    if x < 0 {
        return 0;
    }
    let mut acc = x / 3 + 7 / 3;
    if x % 3 + 7 % 3 >= 3 {
        acc += 1;
    }
    acc
}
