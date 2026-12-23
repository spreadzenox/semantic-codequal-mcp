pub fn count(xs: &[i64], k: i64) -> i64 {
    let mut n = 0;
    for x in xs.iter() {
        if *x > k {
            n += 1;
        }
    }
    n
}
