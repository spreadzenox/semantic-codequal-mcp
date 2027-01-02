//! What the planner says of every query of a project, to hold against a real
//! database: `plans <dir>` prints one JSON line per table read.
use sci_slow::base::{plan, sql};
use sci_slow::whole::{facts, tables};
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(all) = std::fs::read_dir(dir) else { return };
    for e in all.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir() {
            if !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "vendor" | "dist" | "target") {
                files(&e.path(), out);
            }
        } else {
            out.push(e.path());
        }
    }
}

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let mut paths = Vec::new();
    files(&root, &mut paths);
    paths.sort();
    let mut read = Vec::new();
    for p in &paths {
        let name = p.strip_prefix(&root).unwrap_or(p).to_string_lossy().into_owned();
        if sci_slow::size::elsewhere(&name) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(p) else { continue };
        if name.ends_with(".sql") || name.ends_with(".prisma") {
            read.push(facts::define(&source, &name));
        } else if let Some(tree) = sci_langs::read(&name, &source) {
            read.push(facts::read(&tree, &source, &name));
        }
    }
    let base = tables::schema(&read);
    // `plans <dir> --cost`: what each function costs, and what it is given.
    if std::env::args().nth(2).as_deref() == Some("--cost") {
        let web = sci_slow::whole::link::Web::new(read);
        let costs = sci_slow::whole::cost::Costs::new(&web, &base, &sci_slow::whole::stores::Stores::new(&web));
        for f in 0..web.beats.len() {
            let (ms, given, gives) = costs.told(f);
            let when = web.beats[f].as_ref().map_or(String::new(), |b| format!("{:?} {}", b.when, b.said));
            let twice: Vec<String> = sci_slow::whole::twice::same(&costs, f, 1.0, &mut 30_000).iter().map(|s| format!("{} x{:.0}", web.name(s.what), s.times)).collect();
            println!("{ms:.2} {}:{} {} given {given:?} gives {gives:?} reads {} acts {} twice {twice:?} | {when}", web.path(f), web.fun(f).line, web.name(f), costs.reads[f], costs.acts[f]);
        }
        return;
    }
    for t in base.tables.values() {
        println!("{}", serde_json::json!({"table": t.name, "cols": t.cols.iter().map(|c| &c.name).collect::<Vec<_>>(), "indexes": t.indexes.iter().map(|i| i.on.iter().map(|k| &k.text).collect::<Vec<_>>()).collect::<Vec<_>>(), "engine": format!("{:?}", base.engine), "maker": t.maker}));
    }
    for f in &read {
        for a in &f.asks {
            let reads: Vec<_> = plan::reads(&a.said, &base).into_iter().map(|r| serde_json::json!({"table": r.table, "way": format!("{:?}", r.way), "want": r.want.iter().map(|n| &n.text).collect::<Vec<_>>()})).collect();
            println!("{}", serde_json::json!({"path": f.path, "line": a.at.line, "verb": format!("{:?}", a.said.verb), "into": a.said.into, "open": a.said.blocks.iter().any(|b| b.open), "orm": a.orm, "text": a.text.replace(sql::HOLE, "…"), "reads": reads}));
        }
    }
}
