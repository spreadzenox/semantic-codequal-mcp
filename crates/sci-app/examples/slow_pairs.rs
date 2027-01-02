//! `slow_pairs <repository> [<most>]`: one JSON line for each candidate of slow
//! work, the dearest first, with its signs and the code around each step; the
//! last line says how many there were. A model or a reader chooses among them.
use sci_app::App;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Lines shown before and after the one that matters.
const BEFORE: u32 = 25;
const AFTER: u32 = 20;

fn code(files: &mut HashMap<String, Vec<String>>, root: &Path, path: &str, from: u32, line: u32) -> String {
    let lines = files.entry(path.to_owned()).or_insert_with(|| std::fs::read_to_string(root.join(path)).map_or_else(|_| Vec::new(), |s| s.lines().map(|l| l.chars().take(200).collect()).collect()));
    let first = from.max(line.saturating_sub(BEFORE)).clamp(1, line.max(1));
    (first..=line + AFTER).filter_map(|n| Some(format!("{n}{} {}", if n == line { ">" } else { " " }, lines.get(n as usize - 1)?))).collect::<Vec<_>>().join("\n")
}

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("a repository"));
    let most: usize = std::env::args().nth(2).map_or(1000, |n| n.parse().expect("a number"));
    let app = App::open(&root, None).expect("a repository that can be read");
    let all = sci_app::slow_pairs(&app).expect("the files of the repository");
    let mut files = HashMap::new();
    for (rank, p) in all.iter().take(most).enumerate() {
        let mut out = serde_json::to_value(p).expect("a pair");
        out["rank"] = rank.into();
        // Both ends, and the step before the work: the rest is in `chain`.
        let n = p.chain.len();
        let mut ends: Vec<_> = [0, n.saturating_sub(2), n.saturating_sub(1)].into_iter().filter_map(|i| p.chain.get(i)).collect();
        ends.dedup_by(|a, b| a.place.path == b.place.path && a.place.line == b.place.line);
        out["code"] = ends.iter().map(|s| serde_json::json!({"path": s.place.path, "line": s.place.line, "in": s.place.function, "text": code(&mut files, &root, &s.place.path, s.from, s.place.line)})).collect();
        println!("{out}");
    }
    println!("{}", serde_json::json!({"candidates": all.len(), "shown": all.len().min(most)}));
}
