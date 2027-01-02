//! What the records weigh. `weigh <dir>`
use std::path::Path;
use std::time::Instant;

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let root = Path::new(&root);
    let sci_engine::files::Listed { files, skipped, .. } = sci_engine::files::list(root, std::path::Path::new("/dev/null")).unwrap();
    let t = Instant::now();
    let (mut lines, mut terms, mut units, mut heads, mut functions, mut calls) =
        (0u64, 0, 0, 0, 0, 0);
    let mut batch = [Vec::new(), Vec::new(), Vec::new()];
    for f in &files {
        let Ok(source) = std::fs::read_to_string(root.join(&f.path)) else {
            continue;
        };
        let Some(r) = sci_engine::record::compute(&f.path, &source, "m") else {
            continue;
        };
        lines += r.lines as u64;
        functions += r.functions.len();
        calls += r.unit.calls.len();
        let t: Vec<_> = r.terms.iter().collect();
        let a = postcard::to_stdvec(&t).unwrap();
        let b = postcard::to_stdvec(&r.unit).unwrap();
        let c = postcard::to_stdvec(&r).unwrap().len() - a.len() - b.len();
        terms += a.len();
        units += b.len();
        heads += c;
        batch[0].extend(a);
        batch[1].extend(b);
    }
    let secs = t.elapsed().as_secs_f64();
    let z: Vec<_> = batch
        .iter()
        .map(|b| zstd::bulk::compress(b, 1).unwrap().len())
        .collect();
    println!("{} files, {lines} lines, {functions} functions, {calls} calls, {secs:.1}s one thread, skipped {:?}", files.len(), skipped.iter().map(|(k, v)| (*k, v.len())).collect::<Vec<_>>());
    println!(
        "terms {terms} (zstd {}), units {units} (zstd {}), rest {heads}",
        z[0], z[1]
    );
}
