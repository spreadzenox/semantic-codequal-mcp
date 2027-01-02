//! What a folder holds several times, to read while the finders are tuned.
//!
//!     rules <dir> [least chance] [--json]
//!     rules --facts <file>
//!     rules --time <dir>
use sci_rules::File;
use std::path::{Path, PathBuf};

fn files(root: &Path, dir: &Path, out: &mut Vec<File>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_symlink() || matches!(name.as_ref(), "node_modules" | ".git" | "dist" | "vendor" | "build" | "target" | "journal") {
            continue;
        }
        if path.is_dir() {
            files(root, &path, out);
            continue;
        }
        let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
        if sci_rules::reads(&relative) && path.metadata().is_ok_and(|m| m.len() < 1_500_000) {
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            out.extend(sci_rules::facts(&relative, &source).map(|facts| File { path: relative, facts }));
        }
    }
}

/// Where the time goes: trees, facts of code, facts of data.
fn time(root: &Path) {
    let mut list = Vec::new();
    files(root, root, &mut list);
    let mut spent = [0.0f64; 3];
    for _ in 0..3 {
        for f in &list {
            let source = std::fs::read_to_string(root.join(&f.path)).unwrap_or_default();
            let start = std::time::Instant::now();
            if sci_rules::data::format(&f.path).is_some() {
                std::hint::black_box(sci_rules::facts(&f.path, &source));
                spent[2] += start.elapsed().as_secs_f64();
            } else if let Some(tree) = sci_langs::read(&f.path, &source) {
                spent[0] += start.elapsed().as_secs_f64();
                let start = std::time::Instant::now();
                std::hint::black_box(sci_rules::of(&f.path, &tree, &source));
                spent[1] += start.elapsed().as_secs_f64();
            }
        }
    }
    let start = std::time::Instant::now();
    std::hint::black_box(sci_rules::find(&list));
    println!("{} files, trees {:.0} ms, facts {:.0} ms, data {:.0} ms, find {:.0} ms", list.len(), spent[0] * 333.0, spent[1] * 333.0, spent[2] * 333.0, start.elapsed().as_secs_f64() * 1000.0);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "--time" {
        return time(Path::new(&args[1]));
    }
    if let Some(at) = args.iter().position(|a| a == "--facts") {
        let source = std::fs::read_to_string(&args[at + 1]).expect("readable");
        return println!("{:#?}", sci_rules::facts(&args[at + 1], &source));
    }
    let least: f32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0.5);
    let mut list = Vec::new();
    files(Path::new(&args[0]), Path::new(&args[0]), &mut list);
    let start = std::time::Instant::now();
    let found = sci_rules::find(&list);
    let shown: Vec<_> = found.iter().filter(|f| f.chance >= least).collect();
    if args.iter().any(|a| a == "--json") {
        let place = |p: &sci_rules::Place| serde_json::json!({"path": p.path, "name": p.name, "lines": [p.lines.0, p.lines.1]});
        let said = |f: &&sci_rules::Finding| {
            serde_json::json!({
                "kind": "data", "what": f.what.word(), "count": f.places.len(), "chance": f.chance, "places": f.places.iter().take(12).map(place).collect::<Vec<_>>(),
                "shares": f.shares, "shared": f.shared, "drift": f.drift, "home": f.home, "numbers": f.numbers.to_vec(),
            })
        };
        return println!("{}", serde_json::json!({"names": sci_rules::measure::NAMES.to_vec(), "data": shown.iter().map(said).collect::<Vec<_>>()}));
    }
    for (i, f) in shown.iter().enumerate() {
        println!("#{i} {:.0} % {} ({} places)", f.chance * 100.0, f.what.word(), f.places.len());
        for p in f.places.iter().take(12) {
            println!("    {}:{}-{} {}", p.path, p.lines.0, p.lines.1, p.name);
        }
        println!("  shares {}: {}", f.shared, f.shares.join(" · "));
        f.drift.iter().take(8).for_each(|d| println!("  drift {d}"));
        println!("  home {}\n", f.home.as_deref().unwrap_or("-"));
    }
    println!("{} files, {} shown of {}, {:.2} s to compare", list.len(), shown.len(), found.len(), start.elapsed().as_secs_f32());
}
