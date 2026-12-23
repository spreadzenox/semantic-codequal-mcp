pub fn total(xs: &[i64]) -> i64 {
    let mut acc: i64 = 0;
    let mut i = 0;
    while i < xs.len() {
        acc += xs[i] * 2;
        i += 1;
    }
    acc
}
