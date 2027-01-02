//! Candidate families of repositories, with their numbers, one JSON per line.
//!
//!     families all <repository>...          every candidate, without its code
//!     families sample <n> <repository>...   `n` a repository, with the code to be read
//!     families told <repository>...         what the report says, most code to remove first
//!     families proof <repository>...        all from one chance in four, their proof in full
//!     families sort <repository>...         the list an agent sorts, surest first
//!
//! Half of a sample comes from the head of the report, half from anywhere:
//! what is announced matters most, and the model must know the rest too.
use sci_dup::{Level, Rank};
use sci_engine::copies::{Candidate, Place};
use sci_engine::list::Entry;
use sci_engine::pair::Text;
use sci_engine::{block, Engine};
use serde_json::{json, Value};
use std::path::Path;

/// Families at the head of a report, from which half of a sample is drawn.
const HEAD: usize = 80;
/// Families at the head of a report that are executed.
const PROVED: usize = 200;
/// Places of an entry that the list names.
const PLACES: usize = 400;
/// Lines of a place shown to a judge.
const SHOWN: usize = 60;

fn excerpt(root: &Path, path: &str, (first, last): (u32, u32)) -> String {
    let bytes = std::fs::read(root.join(path)).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<String> = text
        .lines()
        .skip(first as usize - 1)
        .take((last - first + 1) as usize)
        .map(|l| l.chars().take(200).collect())
        .collect();
    if lines.len() <= SHOWN {
        return lines.join("\n");
    }
    let cut = lines.len() - SHOWN;
    let (head, tail) = (lines[..SHOWN * 2 / 3].join("\n"), lines[lines.len() - SHOWN / 3..].join("\n"));
    format!("{head}\n    [... {cut} lines not shown ...]\n{tail}")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (count, repos) = match args[0].as_str() {
        "sample" => (args[1].parse().expect("a number"), &args[2..]),
        _ => (0usize, &args[1..]),
    };
    for repo in repos {
        let root = Path::new(repo);
        let cache = tempfile::tempdir().expect("a directory");
        // Kept from one version of a repository to the next.
        let store = std::env::var_os("SCI_STORE").map(std::path::PathBuf::from);
        let engine = Engine::open(root, Some(store.as_deref().unwrap_or(cache.path()))).expect("a repository");
        let state = engine.refresh(|_, _| {}).expect("read");
        let functions = engine.functions(&state);
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (repo, folder) = (name(root), name(root.parent().unwrap_or(root)));
        let started = std::time::Instant::now();
        if args[0] == "sort" {
            let found = engine.list(&state, &functions);
            let place = |path: &str, name: &str, lines: (u32, u32)| json!({"path": path, "name": name, "lines": [lines.0, lines.1]});
            let row = |p: &Place| place(&p.path, &p.name, p.lines);
            for entry in &found {
                let said = match entry {
                    Entry::Copies(f) => json!({"repo": repo, "kind": f.level, "rank": f.rank, "chance": f.chance, "saved": f.saved, "statements": f.statements,
                        "count": f.places.len(), "places": f.places.iter().take(PLACES).map(row).collect::<Vec<_>>(), "also": f.also.iter().take(PLACES).map(row).collect::<Vec<_>>()}),
                    Entry::Data(f) => json!({"repo": repo, "kind": "data", "what": f.what.word(), "chance": f.chance, "shared": f.shared, "count": f.places.len(),
                        "places": f.places.iter().take(PLACES).map(|p| place(&p.path, &p.name, p.lines)).collect::<Vec<_>>(), "shares": f.shares.iter().take(5).collect::<Vec<_>>()}),
                    Entry::Repeated(f) => json!({"repo": repo, "kind": f.what, "what": f.what, "count": f.places.len(),
                        "places": f.places.iter().take(PLACES).map(|(path, lines)| place(path, "", *lines)).collect::<Vec<_>>(), "shares": f.says}),
                };
                println!("{said}");
            }
            eprintln!("{folder}/{repo}: {} entries, {:.1} s", found.len(), started.elapsed().as_secs_f64());
            continue;
        }
        let proof = args[0] == "proof";
        if proof || args[0] == "told" {
            let mut found = engine.copies(&state, &functions, true);
            found.retain(|f| f.told && (!proof || f.rank != Rank::Foreign && f.chance >= 0.25));
            let sorted = started.elapsed().as_secs_f64();
            let head = if proof { found.len() } else { PROVED.min(found.len()) };
            if std::env::var_os("SCI_LOOK").is_some() {
                for (i, f) in found.chunks_mut(1).enumerate() {
                    eprintln!("FAMILY\t{repo}\t{i}");
                    engine.prove(f);
                }
            } else {
                engine.prove(&mut found[..head]);
            }
            eprintln!("{folder}/{repo}: {} families in {sorted:.1} s, {head} executed in {:.1} s", found.len(), started.elapsed().as_secs_f64() - sorted);
            for f in found {
                let long = if proof { usize::MAX } else { 80 };
                let text = |p: &Place| Text::open(root, &p.path);
                let trees = (proof && f.level == Level::Region).then(|| {
                    let (a, b) = (&f.places[0], &f.places[1]);
                    let both = block::both((&text(a)?, a), (&text(b)?, b))?;
                    Some(both.map(|(tree, f)| tree.dump(f)))
                });
                let places: Vec<Value> = f.places.iter().map(|p| json!([p.path, p.lines.0, p.lines.1])).collect();
                println!("{}", json!({"repo": repo, "lang": folder, "kind": f.level, "rank": f.rank, "chance": f.chance,
                    "saved": f.saved, "members": places, "verdict": f.verdict.map(|v| format!("{v:?}").chars().take(long).collect::<String>()), "trees": trees.flatten()}));
            }
            continue;
        }
        let found = engine.candidates(&state, &functions);
        eprintln!("{folder}/{repo}: {} candidates, {:.1} s", found.list.len(), started.elapsed().as_secs_f64());
        let order = |c: &Candidate| {
            let key = format!("{repo}:{:?}", c.family.members[..2].iter().map(|m| (m.file, m.lines)).collect::<Vec<_>>());
            u64::from_le_bytes(blake3::hash(key.as_bytes()).as_bytes()[..8].try_into().expect("8 bytes"))
        };
        let mut list: Vec<&Candidate> = found.list.iter().collect();
        if args[0] == "sample" {
            let f = |c: &Candidate| c.family.statements as f32 * (c.family.members.len() - 1) as f32;
            let worth = |c: &Candidate| f(c).min(60.0) * sci_engine::model::WORTH.chance(&c.features[..67]) * c.family.members[1].alike;
            list.sort_by(|a, b| worth(b).total_cmp(&worth(a)));
            let mut rest = list.split_off(HEAD.min(list.len()));
            list.sort_by_key(|c| order(c));
            rest.sort_by_key(|c| order(c));
            let few = count - (count / 2).min(rest.len());
            list.truncate(few);
            rest.truncate(count - list.len());
            list.extend(rest);
        }
        for c in list {
            let places: Vec<Value> = c.family.members.iter().take(40).map(|m| json!([found.index.files[m.file as usize].path, m.lines.0, m.lines.1])).collect();
            let mut row = json!({"repo": repo, "lang": folder, "kind": c.family.level, "rank": c.family.rank, "statements": c.family.statements,
                "count": c.family.members.len(), "members": places, "names": c.family.members.iter().take(40).map(|m| found.name(c.family.level, m)).collect::<Vec<_>>(),
                "score": c.family.score, "features": c.features.iter().map(|x| (f64::from(*x) * 1e4).round() / 1e4).collect::<Vec<_>>()});
            if args[0] == "sample" {
                for (side, m) in ["a", "b"].iter().zip(&c.family.members) {
                    let path = &found.index.files[m.file as usize].path;
                    row[side] = json!({"path": path, "name": found.index.name(m), "start_line": m.lines.0, "end_line": m.lines.1, "code": excerpt(root, path, m.lines)});
                }
            }
            println!("{row}");
        }
    }
}
