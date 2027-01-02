//! What jars declare, as sci reads it.
//!
//!     declared <jar>... <class>...      the declarations, and those they need
//!     declared --check <jar>...         every class, counted: read, written, understood
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (jars, names): (Vec<String>, Vec<String>) = args.iter().filter(|a| *a != "--check").cloned().partition(|a| a.ends_with(".jar") || a.ends_with(".aar"));
    let paths: Vec<PathBuf> = jars.iter().map(PathBuf::from).collect();
    if names.len() + jars.len() == args.len() {
        for t in sci_jar::Jars::open(&paths).describe(&names, &|_| false) {
            println!("// {}\n{}", t.path, t.text);
        }
        return;
    }
    let (mut files, mut wrong, mut bytes) = (0, 0, 0);
    for path in paths {
        for t in sci_jar::Jars::open(&[path]).everything() {
            let tree = std::panic::catch_unwind(|| sci_langs::read(&t.path, &t.text)).ok().flatten();
            let whole = tree.is_some_and(|tree| tree.unread.is_empty());
            (files, bytes) = (files + 1, bytes + t.text.len());
            if !whole {
                wrong += 1;
                if wrong <= 25 {
                    println!("// NOT READ WHOLE {}\n{}", t.path, t.text.chars().take(1500).collect::<String>());
                }
            }
        }
    }
    println!("{files} files of declarations, {bytes} bytes, {wrong} not read whole");
}
