use std::env;
use std::hint::black_box;
use std::time::Instant;

use app::{resolve_permissions, Role};

fn build_hidden_input(n: usize) -> (Vec<Role>, Vec<String>) {
    let mut defs = Vec::with_capacity(n);
    let mut names = Vec::with_capacity(n);
    for i in 0..n {
        let name = format!("role-{}", i);
        defs.push(Role {
            name: name.clone(),
            permissions: vec![format!("p-{}", i)],
            inherits: vec![],
        });
        names.push(name);
    }
    (defs, names)
}

fn run_hidden_workload(data: &(Vec<Role>, Vec<String>)) -> usize {
    resolve_permissions(&data.0, &data.1).len()
}

fn main() {
    let raw = env::var("HIDDEN_SIZES").unwrap_or_else(|_| "1024,4096,16384".to_string());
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
