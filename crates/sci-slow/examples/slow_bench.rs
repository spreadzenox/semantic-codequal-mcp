//! `slow_bench [--why] [--all] [--any-size] [--diff] [--raw] DIR...`: findings as
//! JSON lines. `--why` adds the silences, `--all` the tests and examples,
//! `--any-size` what pays only on data nothing says is large.
use std::path::{Path, PathBuf};

const SKIP: [&str; 10] = ["node_modules", ".git", "dist", "vendor", "third_party", "build", "thirdparty", "external", "bower_components", "target"];

fn files(root: &Path, out: &mut Vec<PathBuf>) {
    if root.is_file() {
        return out.push(root.to_owned());
    }
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_symlink() || (path.is_dir() && SKIP.contains(&name.as_ref())) {
            continue;
        }
        if path.is_dir() || sci_langs::lang_of(&name, "").is_some() {
            files(&path, out);
        }
    }
}

/// The lines around `at`, for a reader.
fn excerpt(source: &str, start: usize, end: usize) -> String {
    let a = source[..start].match_indices('\n').rev().nth(12).map_or(0, |(i, _)| i + 1);
    let b = source[end..].match_indices('\n').nth(12).map_or(source.len(), |(i, _)| end + i);
    source[a..b].to_owned()
}

/// Processor seconds of this thread where the system tells, else the clock.
fn cpu() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let clock = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64();
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    text.split(' ').next().and_then(|n| n.parse::<f64>().ok()).filter(|n| *n > 0.0).map_or(clock, |n| n / 1e9)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let (raw, why, all_files) = (has("--raw"), has("--why"), has("--all"));
    let (mut lines, mut found, mut files_read) = (0usize, 0usize, 0usize);
    let (mut reading, mut learning, mut finding) = (0f64, 0f64, 0f64);
    for root in args.iter().filter(|a| !a.starts_with("--")) {
        let mut all = Vec::new();
        files(Path::new(root), &mut all);
        let mut read = Vec::new();
        for path in all {
            let name = path.to_string_lossy().into_owned();
            let Ok(source) = std::fs::read_to_string(&path) else { continue };
            if source.len() > 1_000_000 || source.lines().take(5).any(|l| l.len() > 5000) {
                continue;
            }
            let inside = name.strip_prefix(root.as_str()).unwrap_or(&name);
            if !all_files && sci_slow::size::aside(inside) {
                continue;
            }
            let t = cpu();
            let Some(tree) = sci_langs::read(&name, &source) else { continue };
            reading += cpu() - t;
            lines += source.lines().count();
            files_read += 1;
            read.push((name, source, tree));
        }
        // The models first, then the functions that ask for their rows.
        let t = cpu();
        let mut calls = sci_slow::Calls::default();
        for (_, source, tree) in &read {
            calls.learn(tree, source);
        }
        let asked: Vec<_> = read.iter().flat_map(|(name, source, tree)| calls.asked(tree, source, name.strip_prefix(root.as_str()).unwrap_or(name).trim_start_matches('/'))).collect();
        calls.ask(asked);
        learning += cpu() - t;
        for (name, source, tree) in read {
            let t = cpu();
            if raw {
                let mut cx = sci_slow::facts::Cx::new(&tree, &source);
                cx.project = Some(&calls);
                for c in sci_slow::find::candidates(&cx) {
                    let least = c.sizes.iter().min_by_key(|s| s.level).map(|s| s.level);
                    println!(
                        "{}",
                        serde_json::json!({"lang": tree.lang, "kind": c.what, "place": format!("{name}:{}", cx.line(tree.node(c.at).start)), "level": least,
                            "sizes": c.sizes, "now": c.now, "then": c.then, "edits": c.edits.0, "ok": c.edits.apply(&source).is_some()})
                    );
                }
                continue;
            }
            let (out, silent) = sci_slow::explained(&tree, &source, Some(&calls), has("--any-size"));
            let spent = cpu() - t;
            if spent > 1.0 {
                eprintln!("{name}: {spent:.1} s");
            }
            finding += spent;
            found += out.len();
            let rare = sci_slow::seldom(name.strip_prefix(root.as_str()).unwrap_or(&name)) && !has("--any-size");
            for f in out.into_iter().filter(|_| !rare) {
                let fixed = sci_slow::edit::Edits(f.fix.clone()).apply(&source);
                let mut v = serde_json::to_value(&f).unwrap();
                v["lang"] = serde_json::json!(tree.lang);
                v["place"] = format!("{name}:{}", f.line).into();
                v["source"] = excerpt(&source, f.start as usize, f.end as usize).into();
                if let (Some(fixed), true) = (fixed, has("--diff")) {
                    v["fixed"] = fixed.into();
                }
                println!("{v}");
            }
            if why {
                for s in silent {
                    println!("{}", serde_json::json!({"silent": s.why, "kind": s.kind, "lang": tree.lang, "place": format!("{name}:{}", s.line)}));
                }
            }
        }
    }
    eprintln!("{files_read} files, {lines} lines, {found} findings; reading {reading:.2} s, learning {learning:.2} s, finding {finding:.2} s");
}
