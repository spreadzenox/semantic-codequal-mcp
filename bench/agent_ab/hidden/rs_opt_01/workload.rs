use std::env;
use std::hint::black_box;
use std::time::Instant;

use app::{unique_by, Item};

fn build_hidden_input(n: usize) -> Vec<Item> {
    (0..n)
        .map(|i| Item { id: i as u32, label: format!("item-{}", i) })
        .collect()
}

fn run_hidden_workload(data: &Vec<Item>) -> usize {
    unique_by(data, |item| item.id).len()
}

fn main() {
    let raw = env::var("HIDDEN_SIZES").unwrap_or_else(|_| "200,800,2400".to_string());
    let sizes: Vec<usize> = raw
        .split(',')
        .filter_map(|part| part.trim().parse::<usize>().ok())
        .collect();
    let mut output: Vec<String> = Vec::new();
    for n in sizes {
        let data = build_hidden_input(n);
        let _ = run_hidden_workload(&data);
        let mut best = f64::INFINITY;
        for _ in 0..2 {
            let start = Instant::now();
            let result = run_hidden_workload(&data);
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            black_box(&result);
            if elapsed < best {
                best = elapsed;
            }
        }
        output.push(format!(
            "{{\"n\":{},\"metrics\":{{\"elapsed_ms\":{:.6}}}}}",
            n, best
        ));
    }
    println!("{{\"sizes\":[{}]}}", output.join(","));
}
