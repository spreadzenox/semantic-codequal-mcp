//! Duplicates of real repositories: time, memory, families.
//!
//!     dup_bench <dir>... [--alike 0.5] [--threads 4] [--log <file>]
//!               [--brute] [--json <file>] [--show <n>]
//!               [--sample <n> --seed <n> --level Gapped --rank Code --band 0.6 0.7 --size 8 99]
use sci_dup::{ingest, Index, Level, Log, Member, Options, Rank};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if path.is_symlink() || name == ".git" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, out);
        } else if sci_langs::lang_of(&name, "").is_some() && std::fs::metadata(&path).is_ok_and(|m| m.len() < 4 << 20) {
            let shown = path.strip_prefix(root.parent().unwrap_or(root)).unwrap_or(&path);
            out.push((shown.to_string_lossy().into_owned(), path));
        }
    }
}

fn peak_mb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap_or("");
    line.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) / 1024
}

/// Processor time so far: what a loaded machine cannot distort.
fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap_or("").split_whitespace().collect();
    let ticks = |i: usize| fields.get(i).and_then(|f| f.parse::<f64>().ok()).unwrap_or(0.0);
    (ticks(11) + ticks(12)) / 100.0
}

fn main() {
    let mut options = Options::default();
    let (mut level, mut rank, mut band, mut size) = (None, "Code".to_owned(), (0.0f32, 1.1f32), (0u32, u32::MAX));
    let (mut roots, mut log, mut json, mut show, mut sample, mut seed, mut brute) =
        (Vec::new(), None, None, 0usize, 0usize, 1u64, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--alike" => options.alike = value().parse().expect("a number"),
            "--threads" => options.threads = value().parse().expect("a number"),
            "--log" => log = Some(PathBuf::from(value())),
            "--json" => json = Some(PathBuf::from(value())),
            "--show" => show = value().parse().expect("a number"),
            "--sample" => sample = value().parse().expect("a number"),
            "--seed" => seed = value().parse().expect("a number"),
            "--level" => level = Some(value()),
            "--rank" => rank = value(),
            "--band" => band = (value().parse().expect("a number"), value().parse().expect("a number")),
            "--size" => size = (value().parse().expect("a number"), value().parse().expect("a number")),
            "--brute" => brute = true,
            _ => roots.push(PathBuf::from(arg)),
        }
    }
    let mut files = Vec::new();
    roots.iter().for_each(|r| walk(r, r, &mut files));
    let log = log.map(|p| Log::open(&p).expect("a log"));
    let start = Instant::now();
    let (index, told) = ingest(&files, log.as_ref(), options.threads, sci_langs::read);
    let read = start.elapsed().as_secs_f64();
    let read_cpu = cpu_seconds();
    let after_read = peak_mb();
    let start = Instant::now();
    let report = index.families(&options);
    let find = start.elapsed().as_secs_f64();
    let find_cpu = cpu_seconds() - read_cpu;
    let s = &report.stats;
    let encoded: usize = index.files.iter().map(|f| f.record.encode().len()).sum();
    println!(
        "files {} lines {} functions {} | read {read:.1} s, cpu {read_cpu:.1} (new {}, reused {}, unreadable {}) find {find:.1} s, cpu {find_cpu:.1} {:?} | peak {} MB (read {after_read}) | record {:.1} MB, {:.1} MB per million lines",
        s.files, s.lines, s.units - s.files, told.read, told.reused, told.unreadable.len(),
        s.seconds.iter().map(|(n, t)| format!("{n} {t:.2}")).collect::<Vec<_>>(),
        peak_mb(), encoded as f64 / 1e6, encoded as f64 / s.lines.max(1) as f64,
    );
    println!(
        "joined {} grams {} visits {} verified {} gapped pairs {} | steps {} repeats {} | covered {}",
        s.joined, s.grams, s.visits, s.verified, s.gapped_pairs, s.steps, s.repeats, s.covered
    );
    let mut table: BTreeMap<(Level, Rank), (usize, u64, usize)> = BTreeMap::new();
    for f in &report.families {
        let t = table.entry((f.level, f.rank)).or_default();
        t.0 += 1;
        t.1 += f.pairs;
        t.2 = t.2.max(f.members.len());
    }
    for ((level, rank), (n, pairs, most)) in &table {
        println!("  {level:?} {rank:?}: {n} families, {pairs} pairs, largest {most}");
    }
    if brute {
        let (_, bags) = index.bags(&options);
        let sets = sci_dup::join::Sets::new(&bags);
        let start = Instant::now();
        let mut fast: Vec<(u32, u32)> = sets
            .pairs(options.alike, options.threads, None, |_, _| true, Vec::new, |v, a, b, _| v.push((a, b)))
            .0
            .concat();
        let quick = start.elapsed().as_secs_f64();
        fast.sort_unstable();
        let start = Instant::now();
        let slow = sets.brute(options.alike);
        println!(
            "brute force: {} functions, {} pairs in {:.1} s; join: {} pairs in {quick:.2} s; same list: {}",
            sets.len(), slow.len(), start.elapsed().as_secs_f64(), fast.len(), fast == slow
        );
    }
    let place = |m: &Member| {
        format!("{}:{}-{} {}", index.files[m.file as usize].path, m.lines.0, m.lines.1, index.name(m))
    };
    for f in report.families.iter().take(show) {
        println!("{:?}/{:?} {} statements, {} members, score {:.0}", f.level, f.rank, f.statements, f.members.len(), f.score);
        for m in f.members.iter().take(4) {
            println!("    {:.2} x{} {}", m.alike, m.copies, place(m));
        }
    }
    if sample > 0 {
        let pool: Vec<&sci_dup::Family> = report
            .families
            .iter()
            .filter(|f| format!("{:?}", f.rank) == rank)
            .filter(|f| level.as_ref().is_none_or(|l| format!("{:?}", f.level) == *l))
            .filter(|f| (size.0..size.1).contains(&f.statements))
            .filter(|f| (band.0..band.1).contains(&f.members[1].alike))
            .collect();
        println!("pool {}", pool.len());
        draw(&index, pool, sample, seed, &files);
    }
    if let Some(path) = json {
        let all: Vec<_> = report
            .families
            .iter()
            .map(|f| {
                serde_json::json!({
                    "level": f.level, "rank": f.rank, "statements": f.statements, "pairs": f.pairs, "score": f.score,
                    "members": f.members.iter().map(|m| serde_json::json!({"at": place(m), "copies": m.copies, "alike": m.alike})).collect::<Vec<_>>(),
                    "diff": index.diff(f.level, &f.members[0], &f.members[1]),
                })
            })
            .collect();
        let whole = serde_json::json!({"stats": report.stats, "families": all});
        std::fs::write(path, serde_json::to_vec(&whole).expect("json")).expect("a writable file");
    }
}

/// `n` families at random, with the code of their first two members.
fn draw(index: &Index, mut pool: Vec<&sci_dup::Family>, n: usize, seed: u64, files: &[(String, PathBuf)]) {
    let paths: BTreeMap<&str, &PathBuf> = files.iter().map(|(n, p)| (n.as_str(), p)).collect();
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    for _ in 0..n.min(pool.len()) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let f = pool.swap_remove((x % pool.len() as u64) as usize);
        let (a, b) = (&f.members[0], &f.members[1]);
        println!("\n######## {:?} {:?} alike {:.2} statements {} members {}", f.level, f.rank, b.alike, f.statements, f.members.len());
        for m in [a, b] {
            let path = &index.files[m.file as usize].path;
            println!("--- {path}:{}-{} {}", m.lines.0, m.lines.1, index.name(m));
            let text = std::fs::read(paths[path.as_str()]).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            for line in text.lines().skip(m.lines.0 as usize - 1).take((m.lines.1 - m.lines.0 + 1).min(26) as usize) {
                println!("{}", line.chars().take(120).collect::<String>());
            }
        }
        let d = index.diff(f.level, a, b);
        let short = |s: &str| s.chars().take(30).collect::<String>();
        println!(
            "=== swaps {:?} only_a {:?} only_b {:?} changed {:?} signature {}",
            d.swaps.iter().take(8).map(|s| format!("{}>{}", short(&s.a), short(&s.b))).collect::<Vec<_>>(),
            d.only_a, d.only_b, d.changed, d.signature
        );
    }
}
