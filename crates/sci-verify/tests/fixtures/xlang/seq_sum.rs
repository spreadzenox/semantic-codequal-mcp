pub fn total(xs: &[i64]) -> i64 {
    let mut acc = 0;
    for &x in xs {
        acc += x * 2;
    }
    acc
}
