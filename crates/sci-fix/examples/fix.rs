//! Every correction of a project, for the measure.
//!
//!     fix each <repo> <out>    one patch per correction, against the project as it is
//!     fix all <repo> [<out>]   apply those `sci fix --apply` does, round after round, until none
//!                              is left; the files that changed are copied to <out>
//!     fix every <repo> [<out>] the same for `sci fix --apply --all`
use sci_engine::Engine;
use sci_fix::Project;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = Path::new(&args[1]);
    let cache = std::env::temp_dir().join(format!("sci-fix-{}", std::process::id()));
    let engine = Engine::open(root, Some(&cache)).expect("a project");
    match args[0].as_str() {
        "each" => each(&engine, Path::new(&args[2])),
        how => all(&engine, how == "every", args.get(2).map(Path::new)),
    }
    let _ = std::fs::remove_dir_all(cache);
}

fn each(engine: &Engine, out: &Path) {
    std::fs::create_dir_all(out).expect("a folder");
    let state = engine.refresh(|_, _| {}).expect("readable");
    let functions = engine.functions(&state);
    let families = engine.copies(&state, &functions, true);
    let project = Project::new(engine, &state);
    let mut refused: BTreeMap<String, (usize, u32)> = BTreeMap::new();
    let mut list = Vec::new();
    for family in &families {
        let kind = format!("{:?}/{:?}", family.level, family.rank).to_lowercase();
        match project.propose(family) {
            Ok(fix) => {
                let n = list.len();
                std::fs::write(out.join(format!("{n}.patch")), &fix.diff).expect("written");
                list.push(serde_json::json!({"n": n, "kind": kind, "likely": family.likely(), "removed": fix.removed, "why": fix.why, "left": fix.left,
                    "places": fix.places, "edits": fix.edits}));
            }
            Err(why) => {
                let place = &family.places[0];
                if std::env::var_os("WHY").is_some() {
                    println!("{kind}\t{}\t{}:{} {}\t{why}", family.saved, place.path, place.lines.0, place.name);
                }
                let mut quoted = false;
                let why: String = why.chars().filter(|c| { quoted ^= *c == '`'; !quoted }).take(70).collect();
                let e = refused.entry(format!("{kind} {why}")).or_default();
                *e = (e.0 + 1, e.1 + family.saved);
            }
        }
    }
    let lines: u32 = functions.files.iter().map(|(_, f)| f.lines).sum();
    let removed: i64 = list.iter().filter_map(|f| f["removed"].as_i64()).sum();
    println!("{} families, {} corrections, {removed} lines of {lines}", families.len(), list.len());
    let mut refused: Vec<_> = refused.into_iter().collect();
    refused.sort_by_key(|r| std::cmp::Reverse(r.1 .1));
    for (why, (n, saved)) in refused.iter().take(60) {
        println!("{saved:6} statements {n:5} families  {why}");
    }
    std::fs::write(out.join("fixes.json"), serde_json::to_vec(&list).unwrap()).expect("written");
}

/// A file changes once per round: two corrections of one round never meet.
fn all(engine: &Engine, every: bool, out: Option<&Path>) {
    let (mut fixes, mut removed) = (0, 0);
    let mut changed: HashSet<String> = HashSet::new();
    for round in 1..=12 {
        let state = engine.refresh(|_, _| {}).expect("readable");
        let functions = engine.functions(&state);
        let families = engine.copies(&state, &functions, true);
        let project = Project::new(engine, &state);
        let mut touched: HashSet<String> = HashSet::new();
        let mut done = 0;
        for family in &families {
            if !(every || family.likely()) || family.places.iter().any(|p| touched.contains(&p.path)) {
                continue;
            }
            let Ok(fix) = project.propose(family) else { continue };
            let mut files: BTreeMap<&str, Vec<&sci_fix::Edit>> = BTreeMap::new();
            for edit in &fix.edits {
                files.entry(&edit.path).or_default().push(edit);
            }
            if files.keys().any(|f| touched.contains(*f)) {
                continue;
            }
            for (path, edits) in files {
                let at = engine.root().join(path);
                let source = std::fs::read_to_string(&at).expect("readable");
                std::fs::write(&at, sci_fix::apply(&source, edits).expect("checked")).expect("written");
                touched.insert(path.to_owned());
            }
            done += 1;
            removed += fix.removed;
        }
        fixes += done;
        changed.extend(touched);
        println!("round {round}: {done} corrections, {removed} lines so far");
        if done == 0 {
            break;
        }
    }
    println!("{fixes} corrections, {removed} lines");
    for (path, out) in changed.iter().filter_map(|p| Some((p, out?.join(p)))) {
        std::fs::create_dir_all(out.parent().expect("a file")).expect("a folder");
        std::fs::copy(engine.root().join(path), out).expect("written");
    }
}
