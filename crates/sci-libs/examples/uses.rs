//! How many packages call each function: `uses <directory of fetch.py> > calls.json`.
//! `{language: {"os.path.join": 12, "?.append": 80}}`, one count per package.
mod common;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).unwrap());
    let list = |p: PathBuf| -> Vec<PathBuf> { std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect() };
    let mut packages: Vec<PathBuf> = Vec::new();
    for flat in ["python/site-packages", "npm/node_modules", "ruby/gems", "rust/registry/src/index.crates.io-0", "c/root/usr/include"] {
        for p in list(root.join(flat)) {
            let scoped = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('@'));
            packages.extend(if scoped { list(p) } else { vec![p] });
        }
    }
    packages.extend(list(root.join("php/vendor")).into_iter().flat_map(list));
    let mut stack = vec![root.join("go/pkg/mod")];
    while let Some(p) = stack.pop() {
        for d in list(p) {
            if d.to_string_lossy().contains('@') { packages.push(d) } else if d.is_dir() { stack.push(d) }
        }
    }
    let next = AtomicUsize::new(0);
    let counts: Mutex<BTreeMap<&str, BTreeMap<String, u32>>> = Mutex::default();
    let own = |p: &Path| p.to_string_lossy().contains("@types");
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().unwrap().get() {
            s.spawn(|| {
                while let Some(p) = packages.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut said: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
                    let (mut stack, mut read) = (vec![p.clone()], 0);
                    while let Some(at) = stack.pop() {
                        if at.is_dir() {
                            stack.extend(list(at));
                            continue;
                        }
                        let name = at.to_string_lossy();
                        let small = std::fs::metadata(&at).is_ok_and(|m| m.len() < 400_000);
                        if own(&at) || name.contains(".d.ts") || name.contains(".min.") || !small || read > 400 || sci_langs::lang_of(&name, "").is_none() {
                            continue;
                        }
                        read += 1;
                        let Ok(text) = std::fs::read(&at) else { continue };
                        let text = String::from_utf8_lossy(&text);
                        let Some(tree) = sci_langs::read(&name, &text) else { continue };
                        let imports = common::imports(&tree);
                        said.entry(tree.lang.family().word()).or_default().extend(common::calls(&tree, 0, &imports));
                    }
                    let mut counts = counts.lock().unwrap();
                    for (lang, names) in said {
                        let slot = counts.entry(lang).or_default();
                        *slot.entry("packages".into()).or_default() += 1;
                        names.into_iter().for_each(|n| *slot.entry(n).or_default() += 1);
                    }
                }
            });
        }
    });
    let mut counts = counts.into_inner().unwrap();
    counts.values_mut().for_each(|c| c.retain(|k, n| *n > 1 && k.len() < 90));
    println!("{}", serde_json::to_string(&counts).unwrap());
}
