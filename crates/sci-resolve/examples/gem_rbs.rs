//! Signatures of the gems that publish none, deduced from their sources.
//!
//!     gem_rbs --lib PACK DIR > gem.rbs
//!
//! DIR is the `lib/` of the gem; PACK the signatures of what it uses.
use sci_resolve::{declarations, read, unit::Unit, Project};
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() && !p.is_symlink() {
            walk(&p, out);
        } else if p.extension().is_some_and(|e| e == "rb" || e == "rbs") {
            out.push(p);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut libs, mut dirs) = (Vec::new(), Vec::new());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--lib" {
            libs.push(it.next().expect("a directory"));
        } else {
            dirs.push(a);
        }
    }
    let mut units: Vec<Unit> = Vec::new();
    for (list, library) in [(&dirs, false), (&libs, true)] {
        for dir in list {
            let mut files = Vec::new();
            walk(Path::new(dir), &mut files);
            for file in files {
                let path = file.to_string_lossy().into_owned();
                let source = String::from_utf8_lossy(&std::fs::read(&file).expect("a file")).into_owned();
                if let Some(unit) = declarations(&path, &source) {
                    units.push(unit);
                } else if let Some(tree) = sci_langs::read(&path, &source) {
                    units.push(read(&tree, &source, &path, "", library));
                }
            }
        }
    }
    print!("{}", Project::new(units).rbs());
}
