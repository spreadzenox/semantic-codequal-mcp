//! What `check` and `find` would tell on functions real commits have added,
//! with the raw numbers behind each answer:
//!
//!     chances <commits back> <functions asked a repository> <repository>... > told.jsonl
//!
//! The repositories need their history. One line for each function: where it
//! is, and its first candidates. Nothing of the repositories is run.
//!
//!     chances verdicts < pairs.jsonl > verdicts.jsonl
//!
//! What executing both shows, for pairs `{"key", "a": {"path", "code"}, "b": …}`.
//!
//!     chances alike < pairs.jsonl > alike.jsonl
//!
//! In how many situations both did the same: same, other, refused by one, different outcomes, refused by both, not run.
//!
//!     chances found <directory of repositories> < asked.jsonl > found.jsonl
//!
//! All that `find` compares with a text, for `{"key", "lang", "repo", "path", "code"}`.
use sci_engine::pair::{self, Text};
use sci_engine::reuse::Candidate;
use sci_engine::{parallel, Engine};
use sci_run::{Budget, Verdict};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;

/// Candidates kept for each function.
const KEPT: usize = 3;
/// All those `find` compares.
const READ: usize = 12;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().expect("git");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn lines(source: &str, (first, last): (u32, u32)) -> String {
    source.split('\n').skip(first as usize - 1).take((last - first) as usize + 1).collect::<Vec<_>>().join("\n")
}

fn word(v: &Verdict) -> &'static str {
    match v {
        Verdict::Same => "same",
        Verdict::Equal { .. } => "equal",
        Verdict::Different { .. } => "different",
        Verdict::Mergeable { .. } => "mergeable",
        Verdict::Hollow { .. } => "hollow",
        Verdict::Unsupported { .. } => "unsupported",
    }
}

fn row(c: &Candidate, texts: &dyn Fn(&str) -> Option<Text>) -> Value {
    let other = texts(&c.path);
    let verdict = c.compared.as_ref().and_then(|x| x.verdict.as_ref());
    let assumed = match verdict {
        Some(Verdict::Equal { assuming, .. }) => assuming.len(),
        _ => 0,
    };
    json!({
        "path": c.path, "name": c.name, "lines": [c.lines.0, c.lines.1], "close": c.close, "copies": c.copies.len(),
        "chance": c.chance, "again": c.again, "told": c.told, "verdict": verdict.map(word), "assumed": assumed,
        "f": c.compared.as_ref().map(|x| x.features.to_vec()),
        "code": other.as_ref().map(|t| lines(&t.source, c.lines)),
    })
}

fn verdicts() {
    let pairs: Vec<Value> = std::io::stdin().lines().map(|l| serde_json::from_str(&l.expect("text")).expect("a pair")).collect();
    let said = parallel(&pairs, |p| {
        let texts = ["a", "b"].map(|s| Text::draft(p[s]["path"].as_str()?, p[s]["code"].as_str()?));
        let [Some(a), Some(b)] = texts else { return None };
        let budget = Budget { values: true, ..Budget::default() };
        let verdict = pair::execute(&a.side(a.tree.functions().next()?), &b.side(b.tree.functions().next()?), &budget);
        Some(word(&verdict))
    });
    pairs.iter().zip(said).for_each(|(p, v)| println!("{}", json!({"key": p["key"], "verdict": v})));
}

/// In how many situations both did the same, for the pairs of `verdicts`.
fn alike() {
    let pairs: Vec<Value> = std::io::stdin().lines().map(|l| serde_json::from_str(&l.expect("text")).expect("a pair")).collect();
    let said = parallel(&pairs, |p| {
        let texts = ["a", "b"].map(|s| Text::draft(p[s]["path"].as_str()?, p[s]["code"].as_str()?));
        let [Some(a), Some(b)] = texts else { return None };
        let (f, g) = (a.tree.functions().next()?, b.tree.functions().next()?);
        let budget = Budget { total: 400_000, ..Budget::default() };
        let x = sci_run::alike((&a.tree, f), (&b.tree, g), &budget, 40);
        let verdict = pair::execute(&a.side(f), &b.side(g), &Budget { values: true, ..Budget::default() });
        Some(json!([x.same, x.differ, x.lonely, x.outcomes, x.outside, x.refused, word(&verdict)]))
    });
    pairs.iter().zip(said).for_each(|(p, v)| println!("{}", json!({"key": p["key"], "alike": v})));
}

fn found(root: &Path) {
    let mut by_repo: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for line in std::io::stdin().lines() {
        let q: Value = serde_json::from_str(&line.expect("text")).expect("a question");
        by_repo.entry(format!("{}/{}", q["lang"].as_str().expect("lang"), q["repo"].as_str().expect("repo"))).or_default().push(q);
    }
    for (repo, asked) in by_repo {
        let (root, cache) = (root.join(&repo), tempfile::tempdir().expect("a directory"));
        let engine = Engine::open(&root, Some(cache.path())).expect("a repository");
        let functions = engine.functions(&engine.refresh(|_, _| {}).expect("read"));
        let said = parallel(&asked, |q| {
            let list = engine.find(&functions, q["path"].as_str()?, q["code"].as_str()?, READ);
            let list: Vec<Value> = list.iter().map(|c| row(c, &|path| Text::open(&root, path))).collect();
            Some(json!({"key": q["key"], "found": list}))
        });
        said.into_iter().flatten().for_each(|x| println!("{x}"));
        eprintln!("{repo}: {}", asked.len());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "verdicts" {
        return verdicts();
    }
    if args[0] == "alike" {
        return alike();
    }
    if args[0] == "found" {
        return found(Path::new(&args[1]));
    }
    let (back, each): (usize, usize) = (args[0].parse().expect("a number"), args[1].parse().expect("a number"));
    for repo in &args[2..] {
        let started = std::time::Instant::now();
        let root = Path::new(repo).canonicalize().expect("a repository");
        let commits: Vec<String> = git(&root, &["log", "--first-parent", "--format=%H", "-n", &(back + 1).to_string()]).lines().map(String::from).collect();
        let Some(base) = commits.last().filter(|_| commits.len() > 1) else { continue };
        let cache = tempfile::tempdir().expect("a directory");
        let engine = Engine::open(&root, Some(cache.path())).expect("a repository");
        let state = engine.refresh(|_, _| {}).expect("read");
        let functions = engine.functions(&state);
        let texts = |path: &str| Text::open(&root, path);
        let name = repo.trim_end_matches('/').rsplit('/').take(2).collect::<Vec<_>>();
        let said = |by: &str, path: &str, name_: &str, at: (u32, u32), new: bool, found: &[Candidate]| {
            let text = texts(path)?;
            let found: Vec<Value> = found.iter().take(KEPT).map(|c| row(c, &texts)).collect();
            Some(json!({
                "repo": name[0], "lang": name[1], "by": by, "path": path, "name": name_, "lines": [at.0, at.1], "new": new,
                "steps": commits.len() - 1, "test": sci_dup::is_test(path), "code": lines(&text.source, at), "found": found,
            }))
        };
        let checked = engine.check(&state, &functions, base, KEPT).expect("a check");
        // All of them: those left out would be the ones nobody ever judged.
        let mut out = parallel(&checked.written, |w| said("check", &w.path, &w.name, w.lines, w.new, w.candidates.get(..1)?));
        // Functions of the files these commits touched, whose name was not there.
        let mut old: HashMap<&str, String> = HashMap::new();
        let mut added = Vec::new();
        for w in checked.written.iter().filter(|w| w.new && w.lines.1 - w.lines.0 >= 2 && !w.name.is_empty()) {
            let bare = w.name.rsplit(['.', ':']).next().unwrap_or("");
            let before = old.entry(&w.path).or_insert_with(|| git(&root, &["show", &format!("{base}:{}", w.path)]));
            if !before.contains(bare) {
                added.push(w);
            }
        }
        // The same draw every time, in no order of theirs.
        added.sort_by_key(|w| blake3::hash(format!("{repo}{}{}", w.path, w.name).as_bytes()).to_hex().to_string());
        added.truncate(each);
        out.extend(parallel(&added, |w| {
            let source = texts(&w.path)?.source;
            let found = engine.find(&functions, &w.path, &lines(&source, w.lines), KEPT + 1);
            // As it stands in its file, it is no answer.
            let other = |c: &Candidate| c.path != w.path || c.lines.0 > w.lines.1 || w.lines.0 > c.lines.1;
            let found: Vec<Candidate> = found.into_iter().filter(other).collect();
            said("find", &w.path, &w.name, w.lines, true, &found)
        }));
        let mut told = 0;
        for x in out.into_iter().flatten() {
            println!("{x}");
            told += 1;
        }
        eprintln!("{repo}: {} written, {} added, {told} told, {:.0} s", checked.written.len(), added.len(), started.elapsed().as_secs_f32());
    }
}
