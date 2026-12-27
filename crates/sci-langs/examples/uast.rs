//! Measure the adapters on real code.
//!
//!     uast check <dir>...     one JSON report over every readable file
//!     uast dump <file>        the tree, one statement per line
use sci_uast::Kind;
use std::collections::{hash_map::DefaultHasher, BTreeMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Instant;

const SKIP: [&str; 6] = ["node_modules", ".git", "dist", "vendor", "third_party", "build"];

fn files(root: &Path, out: &mut Vec<PathBuf>) {
    if root.is_file() {
        return out.push(root.to_owned());
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((verb, rest)) if verb == "dump" => {
            for path in rest {
                let source = std::fs::read_to_string(path).expect("readable file");
                let tree = sci_langs::read(path, &source).expect("known language");
                for child in tree.children(0) {
                    println!("{}", tree.dump(child));
                }
                println!("{:?} {:?}", tree.coverage(), tree.check());
            }
        }
        Some((verb, rest)) if verb == "check" => check(rest),
        _ => eprintln!("uast check <dir>... | uast dump <file>"),
    }
}

fn check(roots: &[String]) {
    std::panic::set_hook(Box::new(|_| {}));
    let mut paths = Vec::new();
    for root in roots {
        files(Path::new(root), &mut paths);
    }
    let (mut read, mut clean, mut bytes, mut lines, mut nodes) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut functions, mut opaque_nodes, mut unread_bytes) = (0u64, 0u64, 0u64);
    let mut opaque: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let (mut panics, mut faults, mut unread) = (Vec::new(), Vec::new(), Vec::new());
    // Trees that differ when read again, and what all of them say: the same in another process.
    let (mut unstable, mut digest) = (0u64, DefaultHasher::new());
    let start = Instant::now();
    for path in &paths {
        let Ok(source) = std::fs::read_to_string(path) else {
            continue;
        };
        let name = path.to_string_lossy().into_owned();
        let tree = match std::panic::catch_unwind(|| sci_langs::read(&name, &source)) {
            Ok(Some(tree)) => tree,
            Ok(None) => continue,
            Err(_) => {
                panics.push(name);
                continue;
            }
        };
        read += 1;
        unstable += u64::from(sci_langs::read(&name, &source).as_ref() != Some(&tree));
        tree.dump(0).hash(&mut digest);
        bytes += source.len() as u64;
        lines += source.lines().count() as u64;
        nodes += tree.nodes.len() as u64;
        functions += tree.functions().count() as u64;
        if let Err(found) = tree.check() {
            faults.push(format!("{name}: {} (node {})", found[0].reason, found[0].node));
        }
        let cover = tree.coverage();
        clean += u64::from(cover.unread == 0);
        unread_bytes += cover.unread_bytes as u64;
        opaque_nodes += cover.opaque as u64;
        if cover.unread > 0 {
            let line = source[..tree.unread[0].0 as usize].lines().count();
            unread.push(format!("{name}:{line} ({} bytes)", cover.unread_bytes));
        }
        for node in tree.nodes.iter().filter(|n| n.kind == Kind::Opaque) {
            let slot = opaque.entry(tree.text(node.sym).to_owned()).or_default();
            slot.0 += 1;
            if slot.1.is_empty() {
                let line = source[..node.start as usize].lines().count().max(1);
                slot.1 = format!("{name}:{line}");
            }
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    let mut kinds: Vec<_> = opaque.into_iter().collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1 .0));
    let share = |part: u64, whole: u64| part as f64 / whole.max(1) as f64;
    let report = serde_json::json!({
        "files": read, "lines": lines, "functions": functions, "nodes": nodes,
        "panics": panics.len(), "panic_files": panics.iter().take(20).collect::<Vec<_>>(),
        "unstable": unstable, "digest": format!("{:016x}", digest.finish()), "contract_faults": faults.len(), "fault_examples": faults.iter().take(20).collect::<Vec<_>>(),
        "files_fully_read": share(clean, read),
        "bytes_read": 1.0 - share(unread_bytes, bytes),
        "unread_examples": unread.iter().take(40).collect::<Vec<_>>(),
        "opaque_nodes": share(opaque_nodes, nodes),
        "opaque_kinds": kinds.iter().take(60).map(|(k, (n, at))| serde_json::json!([k, n, at])).collect::<Vec<_>>(),
        "seconds": seconds, "lines_per_second": (lines as f64 / seconds.max(1e-9)) as u64,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
