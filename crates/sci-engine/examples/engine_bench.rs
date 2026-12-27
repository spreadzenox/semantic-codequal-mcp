//! `engine_bench <dir>`: first index, second refresh, load, one search, resolution.
use std::path::Path;
use std::time::Instant;

fn rss() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let cache = std::env::temp_dir().join(format!("sci-bench-{}", std::process::id()));
    let cache = std::env::args()
        .nth(2)
        .map_or(cache, |c| Path::new(&c).to_owned());
    let engine = sci_engine::Engine::open(Path::new(&root), Some(&cache)).unwrap();
    for _ in 0..2 {
        let state = engine.refresh(|_, _| {}).unwrap();
        println!(
            "refresh {:?}, index {} MB, peak {} MB",
            state.report,
            engine.index_bytes() >> 20,
            rss()
        );
    }
    let state = engine.refresh(|_, _| {}).unwrap();
    println!(
        "skipped {:?}",
        state
            .skipped
            .iter()
            .map(|(k, v)| (*k, v.len()))
            .collect::<Vec<_>>()
    );
    let t = Instant::now();
    let f = engine.functions(&state);
    let lines: u64 = f.files.iter().map(|x| x.1.lines as u64).sum();
    println!(
        "{lines} lines, {} functions loaded and indexed in {:.2}s, peak {} MB",
        f.docs.len(),
        t.elapsed().as_secs_f64(),
        rss()
    );
    let t = Instant::now();
    let found = f.index.search(f.terms(f.docs.len() as u32 / 2), 10, |_| true);
    println!(
        "one search {:.1} ms, {} results",
        t.elapsed().as_secs_f64() * 1e3,
        found.len()
    );
    drop(f);
    let t = Instant::now();
    let mut p = sci_resolve::Project::new(engine.units(&state));
    println!(
        "units loaded and linked in {:.2}s, peak {} MB",
        t.elapsed().as_secs_f64(),
        rss()
    );
    let t = Instant::now();
    let answers = p.resolve();
    println!(
        "{} calls resolved in {:.2}s, peak {} MB",
        answers.iter().map(Vec::len).sum::<usize>(),
        t.elapsed().as_secs_f64(),
        rss()
    );
    if std::env::args().nth(2).is_none() {
        let _ = std::fs::remove_dir_all(cache);
    }
}
