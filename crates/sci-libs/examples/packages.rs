//! Reads installed packages: `packages <directory with the layout of fetch.py> [show <package>...]`.
use sci_libs::installed::{self, Package};
use sci_libs::shelf;
use sci_uast::Lang;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = Path::new(&args[0]);
    let mut all: Vec<Package> = Vec::new();
    for line in std::fs::read_to_string(root.join("report.jsonl")).unwrap().lines() {
        let r: serde_json::Value = serde_json::from_str(line).unwrap();
        if r["ok"] != true {
            continue;
        }
        let (name, version) = (r["name"].as_str().unwrap().to_owned(), r["version"].as_str().unwrap().to_owned());
        let one = |lang, dir: PathBuf, mark: PathBuf| Package { lang, name: name.clone(), version: version.clone(), dir, mark };
        let escaped: String = name.chars().flat_map(|c| if c.is_uppercase() { vec!['!', c.to_ascii_lowercase()] } else { vec![c] }).collect();
        all.push(match r["ecosystem"].as_str().unwrap() {
            "python" => {
                let site = root.join("python/site-packages");
                let normal = |n: &str| n.to_lowercase().replace(['_', '.'], "-");
                let info = std::fs::read_dir(&site).unwrap().flatten().map(|e| e.path()).find(|p| {
                    let n = p.file_name().unwrap().to_string_lossy().into_owned();
                    n.strip_suffix(".dist-info").and_then(|n| n.rsplit_once('-')).is_some_and(|x| normal(x.0) == normal(&name))
                });
                one(Lang::Python, site, info.unwrap_or_default().join("RECORD"))
            }
            "npm" => one(Lang::TypeScript, root.join("npm/node_modules").join(&name), root.join("npm/node_modules").join(&name).join("package.json")),
            "go" => one(Lang::Go, root.join(format!("go/pkg/mod/{escaped}@{version}")), root.join(format!("go/pkg/mod/{escaped}@{version}"))),
            "rust" => one(Lang::Rust, root.join(format!("rust/registry/src/index.crates.io-0/{name}-{version}")), root.join("report.jsonl")),
            "ruby" => one(Lang::Ruby, root.join(format!("ruby/gems/{name}-{version}")), root.join("report.jsonl")),
            "php" => one(Lang::Php, root.join("php/vendor").join(name.to_lowercase()), root.join("report.jsonl")),
            "swift" => one(Lang::Swift, root.join("swift/.build/checkouts").join(&name), root.join("swift/Package.resolved")),
            "csharp" => one(Lang::CSharp, root.join("csharp/packages").join(name.to_lowercase()).join(&version), root.join("report.jsonl")),
            _ => one(Lang::C, root.join("c/root/usr/include"), root.join(format!("c/lists/{name}:amd64.list"))),
        });
    }
    if args.get(1).is_some_and(|a| a == "show") {
        for p in all.iter().filter(|p| args[2..].contains(&p.name)) {
            let e = installed::read(p);
            println!("== {} {} {}: {}", p.lang.word(), p.name, p.version, e.len());
            for e in e.iter().step_by((e.len() / 25).max(1)) {
                println!("  {} | {} | {} | {} | {}:{} does {} {}", e.from, e.name, e.signature, e.about.chars().take(90).collect::<String>(), e.file, e.line, e.does.len(), if e.raised { "raised" } else { "" });
            }
        }
        return;
    }
    let start = std::time::Instant::now();
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().unwrap().get() {
            s.spawn(|| {
                while let Some(p) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let t = std::time::Instant::now();
                    eprintln!("> {} {}", p.lang.word(), p.name);
                    let read = std::panic::catch_unwind(|| installed::read(p));
                    let panicked = read.is_err();
                    let e = read.unwrap_or_default();
                    let bytes = shelf::build(&e).len();
                    let described = e.iter().filter(|e| !e.about.is_empty()).count();
                    eprintln!("< {} {}", p.lang.word(), p.name);
                    out.lock().unwrap().push((p.lang.word(), p.name.clone(), e.len(), described, bytes, t.elapsed().as_secs_f64(), panicked));
                }
            });
        }
    });
    let out = out.into_inner().unwrap();
    println!("{} packages in {:.1} s", out.len(), start.elapsed().as_secs_f64());
    let mut slow: Vec<_> = out.iter().map(|o| (o.5, o.0, &o.1, o.2)).collect();
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("slowest: {:?}", &slow[..12.min(slow.len())]);
    let mut langs: Vec<&str> = out.iter().map(|o| o.0).collect();
    langs.sort();
    langs.dedup();
    for l in langs {
        let mine: Vec<_> = out.iter().filter(|o| o.0 == l).collect();
        let full: Vec<_> = mine.iter().filter(|o| o.2 > 0).collect();
        let sum = |f: &dyn Fn(&&&(&str, String, usize, usize, usize, f64, bool)) -> f64| full.iter().map(f).sum::<f64>();
        let mut empty: Vec<&str> = mine.iter().filter(|o| o.2 == 0).map(|o| o.1.as_str()).collect();
        empty.sort();
        println!("{l}: {} of {} with functions; {} functions, {:.0} % documented; {:.1} MB; {:.2} s each at most {:.1}; {} panics; empty: {}", full.len(), mine.len(), sum(&|o| o.2 as f64), 100.0 * sum(&|o| o.3 as f64) / sum(&|o| o.2 as f64), sum(&|o| o.4 as f64) / 1e6, sum(&|o| o.5) / full.len() as f64, mine.iter().map(|o| o.5).fold(0.0, f64::max), mine.iter().filter(|o| o.6).count(), empty.join(" "));
    }
}
