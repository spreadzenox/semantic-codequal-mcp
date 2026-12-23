pub fn count(xs: &[i64], k: i64) -> i64 {
    let mut n: i64 = 0;
    let mut i = 0;
    while i < xs.len() {
        if xs[i] > k {
            n += 1;
        }
        i += 1;
    }
    n
}
