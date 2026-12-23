pub fn scale(xs: &[i64]) -> Vec<i64> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < xs.len() {
        out.push(xs[i] * 3 - 1);
        i += 1;
    }
    out
}
