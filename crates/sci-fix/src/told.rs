//! What other files count on, that no name says: the text of a file that a test
//! reads, the files that a page lists, a method called on something else.
use crate::project::{directory, words, Project};
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, NONE};
use std::collections::HashSet;
use std::rc::Rc;

pub fn told(project: &Project, made: &[(Rc<Option<Text>>, Text)]) -> Option<String> {
    let fresh = made.iter().any(|(old, new)| old.is_none() && script(new.tree.lang));
    made.iter().find_map(|(old, new)| {
        let old = (**old).as_ref()?;
        if let Some(test) = read_by(project, &old.path) {
            return Some(format!("{test} reads the text of {}", old.path));
        }
        if let Some(page) = Some(old).filter(|o| fresh && script(o.tree.lang)).and_then(|o| listed(project, &o.path)) {
            return Some(format!("{page} lists the files it loads: a new one is not among them"));
        }
        detached(project, old, new).map(|(method, test)| format!("{test} calls `{method}` on an object of its own, that has not what is added"))
    })
}

fn script(lang: Lang) -> bool {
    matches!(lang, Lang::JavaScript | Lang::TypeScript)
}

/// The test that opens this file, not only what it gives: running it, or loading it
/// by its path, asks nothing of its text.
fn read_by(project: &Project, path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    let word = words(name.rsplit_once('.').map_or(name, |n| n.0)).max_by_key(|w| w.len())?;
    let mut all: Vec<&str> = project.holding(word).filter(|p| *p != path && sci_dup::is_test(p)).collect();
    all.sort_unstable();
    all.into_iter().find(|p| project.beside(p).is_some_and(|s| reads(&s, name))).map(str::to_owned)
}

/// `read("a.js")`, `const page = join(src, "a.js")` then `read(page)`, `source("a.js")` where `source` reads.
fn reads(test: &str, name: &str) -> bool {
    const READS: [&str; 7] = ["readFile", "read_text(", "read_to_string", "File.read", "file_get_contents", "os.ReadFile", "open("];
    let opens = |l: &str| READS.iter().any(|r| l.contains(r)) && !l.contains("urlopen(") && !l.contains("Popen(");
    // `/rest-point.js'`, not `my-rest-point.js`.
    let names = |l: &str| l.match_indices(name).any(|(at, _)| l[..at].ends_with(['/', '\'', '"', '`']) && l[at + name.len()..].starts_with(['\'', '"', '`']));
    let lines: Vec<&str> = test.lines().collect();
    let holds = |l: &str, name: &str| words(l).any(|w| w == name);
    (0..lines.len()).filter(|n| names(lines[*n])).any(|n| {
        let line = lines[n];
        if opens(line) || n > 0 && lines[n - 1].trim_end().ends_with('(') && opens(lines[n - 1]) {
            return true;
        }
        let kept = line.split_once('=').and_then(|(left, _)| words(left.split(':').next().unwrap_or(left)).last());
        if kept.is_some_and(|k| lines.iter().any(|l| opens(l) && holds(l, k))) {
            return true;
        }
        let asked = line.split(name).next().and_then(|l| l.rsplit_once('(')).and_then(|(l, _)| words(l).last());
        asked.is_some_and(|f| (0..lines.len()).any(|at| {
            let made = lines[at].contains(&format!("{f}(")) && ["def ", "function ", "fn ", "func "].iter().any(|w| lines[at].contains(w)) || lines[at].contains(&format!("{f} = "));
            made && lines[at..].iter().take(6).any(|l| opens(l))
        }))
    })
}

/// The page of a folder above that names this script, as it names others.
fn listed(project: &Project, path: &str) -> Option<String> {
    let mut dir = directory(path);
    loop {
        let own = path.strip_prefix(dir)?.trim_start_matches('/');
        let page = project.pages(dir).into_iter().find(|p| project.beside(p).is_some_and(|s| s.matches(".js\"").count() > 2 && s.contains(&format!("{own}\""))));
        if page.is_some() || dir.is_empty() {
            return page;
        }
        dir = directory(dir);
    }
}

/// `Panel.prototype.open.call(fake)`: the method now asks its object for what the fake has not.
fn detached(project: &Project, old: &Text, new: &Text) -> Option<(String, String)> {
    if !script(new.tree.lang) && new.tree.lang != Lang::Python {
        return None;
    }
    let before = asked(old);
    let mut found: Vec<(String, String, String)> = asked(new).into_iter().filter(|m| !before.contains(m)).collect();
    found.sort_unstable();
    found.dedup_by(|a, b| (&a.0, &a.1) == (&b.0, &b.1));
    found.into_iter().find_map(|(class, method, _)| {
        let on_other = |s: &str| if new.tree.lang == Lang::Python {
            s.contains(&format!("{class}.{method}("))
        } else {
            s.contains("prototype") && ["prototype.{}", "{}.call(", "{}.apply(", "{}.bind("].iter().any(|f| s.contains(&f.replace("{}", &method)))
        };
        let mut all: Vec<&str> = project.holding(&method).filter(|p| sci_dup::is_test(p)).collect();
        all.sort_unstable();
        let test = all.into_iter().find(|p| project.beside(p).is_some_and(|s| on_other(&s)))?.to_owned();
        Some((method, test))
    })
}

/// Class, method, and each method that it calls on its own object.
fn asked(text: &Text) -> HashSet<(String, String, String)> {
    let tree = &text.tree;
    let mut out = HashSet::new();
    for call in (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Member && tree.node(*n).role == sci_uast::Role::Callee) {
        let own = tree.child(call, sci_uast::Role::Object).is_some_and(|o| tree.node(o).kind == Kind::This || tree.name(o) == "self");
        if !own {
            continue;
        }
        let up = |n: NodeId| std::iter::successors(Some(n), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE));
        let Some(class) = up(call).find(|n| tree.node(*n).kind == Kind::Class) else { continue };
        let method = up(call).take_while(|n| *n != class).filter(|n| tree.node(*n).kind == Kind::Function && !tree.node(*n).is(flag::LAMBDA) && !tree.name(*n).is_empty()).last();
        if let Some(method) = method {
            out.insert((tree.name(class).to_owned(), tree.name(method).to_owned(), tree.name(call).to_owned()));
        }
    }
    out
}
