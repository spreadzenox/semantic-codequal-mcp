fn bench(n: usize) -> f64 {
    let owned: Vec<String> = (0..n).map(|i| format!("field_{i}")).collect();
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    let t0 = std::time::Instant::now();
    let out = dedup_keys(&refs);
    let dt = t0.elapsed().as_secs_f64();
    assert_eq!(out.len(), n);
    dt
}

fn main() {
    let small = bench(500);
    let large = bench(10000);
    let ratio = large / small.max(1e-9);
    println!("ORACLE_JSON={{\"ops_small\":{:.4},\"ops_large\":{:.4},\"ratio\":{:.2}}}", small * 1000.0, large * 1000.0, ratio);
}
