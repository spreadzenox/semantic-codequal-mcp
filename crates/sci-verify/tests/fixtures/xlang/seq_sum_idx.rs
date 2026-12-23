pub fn total(xs: Vec<i64>) -> i64 {
    let mut acc: i64 = 0;
    for i in 0..xs.len() {
        acc += xs[i] * 2;
    }
    acc
}
