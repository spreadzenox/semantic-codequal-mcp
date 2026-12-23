pub fn keep(xs: &[i64]) -> Vec<i64> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < xs.len() {
        if xs[i] % 2 == 0 {
            out.push(xs[i]);
        }
        i += 1;
    }
    out
}
