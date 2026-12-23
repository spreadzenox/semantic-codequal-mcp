pub fn magnitudes(xs: &[i64]) -> Vec<i64> {
    let mut out: Vec<i64> = vec![];
    for x in xs {
        out.push(x.abs() * 3 - 1);
    }
    out
}
