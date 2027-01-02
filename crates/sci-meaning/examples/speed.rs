//! How fast one core reads: `speed <dir>` over the code files below it.
use sci_meaning::{Asked, Meaning, Parts};
use std::hint::black_box;
use std::time::Instant;

fn texts(dir: &std::path::Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            texts(&path, out);
        } else if path.extension().is_some_and(|e| {
            ["py", "go", "rb", "ts", "js", "php", "cs", "java", "kt"]
                .iter()
                .any(|x| e == *x)
        }) {
            out.extend(std::fs::read_to_string(&path));
        }
    }
}

fn main() {
    let mut files = Vec::new();
    texts(
        std::env::args().nth(1).expect("a folder").as_ref(),
        &mut files,
    );
    // About as long as functions are.
    let mut chunks = Vec::new();
    for file in &files {
        let lines: Vec<&str> = file.lines().collect();
        chunks.extend(lines.chunks(20).map(|c| c.join("\n")));
    }
    chunks.truncate(5000);
    black_box(Meaning::of("warm"));
    let start = Instant::now();
    for code in &chunks {
        black_box(Meaning::of_function(&Parts {
            code,
            path: "a/b/c.py",
            name: "readFile",
            ..Parts::default()
        }));
    }
    let each = start.elapsed().as_secs_f64() / chunks.len() as f64;
    println!(
        "100,000 lines in {} functions: {:.2} s",
        chunks.len(),
        each * 5000.0
    );
    let start = Instant::now();
    black_box(Asked::new("warm", false));
    println!(
        "reader ready in {:.1} ms",
        start.elapsed().as_secs_f64() * 1e3
    );
    let mut times: Vec<f64> = chunks
        .chunks_exact(25)
        .take(100)
        .map(|c| {
            let start = Instant::now();
            let mut asked = Asked::new(&c[0], true);
            for code in &c[1..] {
                let parts = Parts {
                    code,
                    ..Parts::default()
                };
                black_box(asked.as_mut().map(|a| a.correction(&parts, 0.5, 0.5)));
            }
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    // On a shared machine the fastest tenth tells what the work takes.
    let at = |percent: usize| times[times.len() * percent / 100];
    println!(
        "24 candidates read again: {:.1} ms at best, median {:.1}, 95 % under {:.1}",
        at(10),
        at(50),
        at(95)
    );
}
