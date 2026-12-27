//! Functions of real projects recognised by their answers: `answers <directory>...`
//! prints each with the library function, to be read by a person.
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Role};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut stack: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let (mut asked, mut spent, mut worst) = (0, 0.0, 0f64);
    let mut files = Vec::new();
    while let Some(at) = stack.pop() {
        if at.is_dir() {
            if !at.ends_with("node_modules") && !at.ends_with("vendor") {
                stack.extend(std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()));
            }
        } else if sci_langs::lang_of(&at.to_string_lossy(), "").is_some() {
            files.push(at);
        }
    }
    files.sort();
    for path in files {
        let Ok(source) = std::fs::read_to_string(&path) else { continue };
        if source.len() > 500_000 {
            continue;
        }
        let Some(text) = Text::read(&path.to_string_lossy(), source) else { continue };
        for f in text.tree.functions().filter(|f| text.tree.child(*f, Role::Body).is_some()).collect::<Vec<_>>() {
            let side = text.side(f);
            if text.tree.node(f).kind != Kind::Function || text.tree.node(f).is(flag::LAMBDA) {
                continue;
            }
            let start = Instant::now();
            let names = sci_libs::answers::answered(&side);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            asked += 1;
            spent += ms;
            worst = worst.max(ms);
            if !names.is_empty() {
                let node = text.tree.node(f);
                let called = sci_engine::helpers::called(&text.tree, f);
                let already = names.iter().any(|n| called.contains(sci_libs::api::last(n)));
                println!("== {}{} -> {}\n{}\n", if already { "(already) " } else { "" }, path.display(), names.join(", "), text.source[node.start as usize..node.end as usize].chars().take(900).collect::<String>());
            }
        }
    }
    println!("{asked} functions asked, {:.3} ms each, {worst:.1} ms at most", spent / asked.max(1) as f64);
}
