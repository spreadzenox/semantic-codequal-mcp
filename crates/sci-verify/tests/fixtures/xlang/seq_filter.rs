pub fn positives(xs: &[i64]) -> Vec<i64> {
    let mut out = Vec::new();
    for &x in xs {
        if x > 0 {
            out.push(x);
        }
    }
    out
}
