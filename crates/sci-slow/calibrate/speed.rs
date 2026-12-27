use std::collections::HashSet;
use std::hint::black_box;
use std::time::Instant;

fn ns(units: usize, mut f: impl FnMut()) -> f64 {
    (0..5).map(|_| { let t = Instant::now(); f(); t.elapsed().as_nanos() as f64 }).fold(f64::MAX, f64::min) / units as f64
}

fn main() {
    let n = 20_000;
    let xs: Vec<String> = (0..n).map(|i| format!("k{i:05}")).collect();
    let absent = "k9999x".to_string();
    println!(
        "step {} scan {} hash {} remove {}",
        ns(n * 7, || { let mut s = 0; for x in &xs { s += black_box(x).len() * 2; } black_box(s); }),
        ns(50 * n, || for _ in 0..50 { black_box(xs.contains(black_box(&absent))); }),
        ns(5 * n, || for _ in 0..5 { black_box(xs.iter().collect::<HashSet<_>>()); }),
        ns(500 * n, || { let mut v: Vec<u64> = (0..n as u64).collect(); for _ in 0..500 { black_box(v.remove(0)); } }),
    );
}
