pub fn total(xs: &[i64]) -> i64 {
    let mut acc = 0;
    for i in 0..xs.len() - 1 {
        acc += xs[i] * 2;
    }
    acc
}
