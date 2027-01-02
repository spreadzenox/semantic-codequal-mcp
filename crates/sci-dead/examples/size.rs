//! `size <folder>`: lines and words of code of a project, its tests apart, by file.
fn main() {
    let root = std::path::PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let mut out = std::collections::BTreeMap::new();
    for path in sci_engine::files::named(&root, |path| sci_langs::may_read(path)) {
        let Ok(text) = sci_engine::files::text(&root.join(&path)) else { continue };
        let Some(size) = sci_dead::size(&path, &text) else { continue };
        out.insert(path, [size.lines, size.tokens, size.tests]);
    }
    println!("{}", serde_json::to_string(&out).expect("plain data"));
}
