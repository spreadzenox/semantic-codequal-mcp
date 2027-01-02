//! Hide the file of functions that several files already share, and guess it.
//!
//!     place <repo>...    one line a function: how the right file ranked, and the facts of each file
use sci_engine::Engine;
use sci_fix::{place, Project};
use std::path::Path;

fn main() {
    let (mut all, mut first, mut three, mut near) = (0, 0, 0, 0);
    for root in std::env::args().skip(1) {
        let cache = std::env::temp_dir().join(format!("sci-place-{}", std::process::id()));
        let engine = Engine::open(Path::new(&root), Some(&cache)).expect("a project");
        let state = engine.refresh(|_, _| {}).expect("readable");
        let project = Project::new(&engine, &state);
        let (mut n, mut right) = (0, 0);
        for (path, name, users, code) in project.shared() {
            let users: Vec<&str> = users.iter().map(String::as_str).collect();
            let ranked = place::rank(&project, &users, &code, &name, false);
            let at = ranked.iter().position(|c| c.path == path);
            n += 1;
            right += usize::from(at == Some(0));
            three += usize::from(at.is_some_and(|i| i < 3));
            // The file of the first that calls it, as before.
            near += usize::from(users[0] == path);
            for c in ranked.iter().take(60).chain(ranked.iter().skip(60).filter(|c| c.path == path)) {
                println!("{}", serde_json::json!({"repo": root, "fn": format!("{path}:{name}"), "file": c.path, "right": c.path == path, "score": c.score, "facts": c.facts}));
            }
        }
        eprintln!("{root}: {right} of {n}");
        (all, first) = (all + n, first + right);
        let _ = std::fs::remove_dir_all(cache);
    }
    eprintln!("first {first}, among three {three}, file of the first caller {near}, of {all}");
}
