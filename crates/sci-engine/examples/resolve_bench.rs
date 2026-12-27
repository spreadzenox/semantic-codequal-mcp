//! Share of calls whose target is known, as `sci callers` knows it.
//!
//!     resolve_bench [--stubs DIR | --alone] [--site DIR]... [--lang LANG] [--show N] [--why REASON]
//!                   [--names N] [--dump FILE] [--explain FILE:LINE] [--line CLASS] DIR...
//!
//! The libraries are those of the binary; `--stubs` packs them again from the
//! declarations below DIR, `--alone` does without. `--site` is one more
//! directory of installed Python packages. `--lang` counts one language.
//! `--show` prints some calls, `--names` the names most often not known, both
//! for one REASON if given. `--dump` writes one line of JSON per call of the
//! project, for the judges of `bench/v4`; `{}` in its name stands for the
//! repository. `--explain` tells how the calls of one line were read, `--line`
//! prints the ancestors of a class of Ruby.
use sci_engine::library::{self, Pack};
use sci_engine::Engine;
use sci_resolve::unit::Ex;
use sci_resolve::{Answer, Id, Project, Target};
use sci_uast::{Lang, Role};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Line (from 1) and column in bytes of an offset.
fn place(source: &str, at: u32) -> (usize, usize) {
    let before = &source.as_bytes()[..(at as usize).min(source.len())];
    let line = before.iter().filter(|b| **b == b'\n').count() + 1;
    let start = before.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
    (line, before.len() - start)
}

/// How the bench counts an answer.
fn reason(p: &Project, a: &Answer) -> String {
    match &a.target {
        Target::Unknown(why) => format!("{why:?}"),
        Target::OneOf(_) => "OneOf".into(),
        _ if a.observed => "Observed".into(),
        Target::Function(id) | Target::Class(id) if !p.units[id.unit as usize].library => {
            "Repo".into()
        }
        _ => "Library".into(),
    }
}

/// Where the classes of the project are; only the trees know.
type Classes = HashMap<Id, (u32, u32)>;

fn described(p: &Project, sources: &[String], classes: &Classes, target: &Target) -> Vec<Value> {
    let (id, kind, path, span) = match target {
        Target::OneOf(many) => {
            return many.iter().flat_map(|t| described(p, sources, classes, t)).collect()
        }
        Target::Unknown(_) => return vec![],
        Target::Library(name) => {
            return vec![json!({"kind": "library", "name": name, "library": true})]
        }
        Target::Function(id) => (id, "function", &p.function(*id).path, p.function(*id).span),
        Target::Class(id) => {
            (id, "class", &p.class(*id).path, classes.get(id).copied().unwrap_or_default())
        }
    };
    let unit = &p.units[id.unit as usize];
    let source = &sources[id.unit as usize];
    let (start, end) = span;
    let text = source.get(start as usize..end as usize).unwrap_or("");
    let head = text.split(['{', ';']).next().unwrap_or("").split_whitespace();
    let owner = p.owners.get(id).filter(|_| kind == "function");
    vec![json!({
        "kind": kind,
        "name": p.name(target),
        "path": path,
        "class": owner.map(|c| &p.class(*c).path),
        "file": unit.path,
        "line": place(source, start).0,
        "last": place(source, end).0,
        "start": start,
        "end": end,
        "head": head.take(200).collect::<Vec<_>>().join(" "),
        "library": unit.library,
    })]
}

fn called(callee: &Ex) -> Option<&str> {
    match callee {
        Ex::Member(_, name) | Ex::Name(name) | Ex::Implicit(_, name) => Some(name),
        Ex::Import(_, name) => name.as_deref(),
        _ => None,
    }
}

fn dump(file: &str, p: &Project, sources: &[String], own: &[usize], answers: &[Vec<Answer>]) {
    let mut out = std::io::BufWriter::new(std::fs::File::create(file).expect("a writable file"));
    let trees: Vec<_> = own.iter().map(|u| sci_langs::read(&p.units[*u].path, &sources[*u])).collect();
    let mut classes = Classes::new();
    for (u, tree) in own.iter().copied().zip(&trees) {
        for (c, class) in p.units[u].classes.iter().enumerate() {
            if let Some(node) = tree.as_ref().map(|t| t.node(class.node)) {
                classes.insert(Id { unit: u as u32, item: c as u32 }, (node.start, node.end));
            }
        }
    }
    let described = |target: &Target| described(p, sources, &classes, target);
    for (u, tree) in own.iter().copied().zip(&trees) {
        let (unit, source) = (&p.units[u], &sources[u]);
        for (site, a) in unit.calls.iter().zip(&answers[u]) {
            let (start, end) = (place(source, site.span.0), place(source, site.span.1));
            // Where run-time tools and compilers say the call is.
            let callee = tree.as_ref().and_then(|t| Some(t.node(t.child(site.node, Role::Callee)?)));
            let (from, to) = callee.map_or(site.span, |c| (c.start, c.end));
            let why = match &a.target {
                Target::Unknown(why) => format!("{why:?}"),
                _ => String::new(),
            };
            let likely = a.likely.map(|id: Id| described(&Target::Function(id)).remove(0));
            let row = json!({
                "path": unit.path,
                "span": [start.0, start.1, end.0, end.1],
                "bytes": [site.span.0, site.span.1],
                "callee": source.get(from as usize..to as usize),
                "name": called(&site.callee),
                "name_line": place(source, to.max(1) - 1).0,
                "answer": reason(p, a),
                "targets": described(&a.target),
                "observed": a.observed,
                "basis": a.basis,
                "why": why,
                "likely": likely,
            });
            writeln!(out, "{row}").expect("a writable file");
        }
    }
}

const COLUMNS: [&str; 7] = ["exact", "repo", "lib", "seen", "one-of", "likely", "path"];

/// Repository, library, observed, one-of, likely, path only, all.
#[derive(Clone, Copy, Default)]
struct Count([usize; 7]);

impl Count {
    fn share(&self, n: usize) -> f64 {
        100.0 * n as f64 / self.0[6].max(1) as f64
    }

    fn row(&self, title: &str) -> String {
        let n = &self.0;
        let title: String = title.chars().take(32).collect();
        let mut out = format!("{title:32} {:>7}", n[6]);
        for part in [n[0] + n[1], n[0], n[1], n[2], n[3], n[4], n[5]] {
            out += &format!(" {:>5.1}%", self.share(part));
        }
        out
    }
}

/// Most memory this process has held, in MB.
fn peak() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    line.and_then(|l| l.trim().split(' ').next()?.parse::<usize>().ok()).unwrap_or(0) / 1024
}

fn main() {
    let (mut stubs, mut alone, mut sites, mut dirs) = (None, false, Vec::new(), Vec::new());
    let (mut show, mut names) = (0usize, 0usize);
    let (mut why, mut only, mut to, mut at) = (None, None, None, None::<String>);
    let mut ancestors = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--stubs" => stubs = it.next().map(PathBuf::from),
            "--alone" => alone = true,
            "--site" => sites.push(PathBuf::from(it.next().unwrap())),
            "--show" => show = it.next().unwrap().parse().unwrap(),
            "--names" => names = it.next().unwrap().parse().unwrap(),
            "--why" => why = it.next(),
            "--lang" => only = it.next().and_then(|l| Lang::ALL.iter().copied().find(|x| x.word() == l)),
            "--dump" => to = it.next(),
            "--explain" => at = it.next(),
            "--line" => ancestors.push(it.next().unwrap()),
            _ => dirs.push(a),
        }
    }
    let packs = || -> Vec<Pack> {
        match &stubs {
            _ if alone => vec![],
            Some(dir) => library::NAMES.iter().filter_map(|n| Pack::build(dir, n)).filter(|p| only.is_none_or(|l| p.about().1.contains(&l))).collect(),
            None => library::shipped(),
        }
    };
    let head: String = COLUMNS.iter().map(|c| format!(" {c:>6}")).collect();
    println!("{:32} {:>7}{head}  why not", "repository", "calls");
    let mut missed: BTreeMap<String, usize> = BTreeMap::new();
    let mut sum = Count::default();
    let (cache, mut texts) = (tempfile::tempdir().unwrap(), HashMap::new());
    if to.is_some() {
        texts.extend(packs().iter().flat_map(Pack::texts));
    }
    for dir in &dirs {
        let title = Path::new(dir).file_name().unwrap().to_string_lossy();
        let index = tempfile::tempdir().unwrap();
        let engine = Engine::open(Path::new(dir), Some(index.path())).unwrap();
        let engine = engine.with_packs(packs()).with_sites(sites.clone()).with_libraries(cache.path());
        let t = Instant::now();
        let state = engine.refresh(|_, _| {}).unwrap();
        let read_time = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let calls = engine.calls(&state);
        let linked = t.elapsed().as_secs_f64();
        // Again, with the libraries read before.
        let t = Instant::now();
        drop(engine.calls(&state));
        let again = t.elapsed().as_secs_f64();
        let (p, answers) = (&calls.project, &calls.answers);
        let own: Vec<usize> = (0..p.units.len())
            .filter(|u| !p.units[*u].library && !p.units[*u].manifest && only.is_none_or(|l| p.units[*u].lang == l))
            .collect();
        let mut sources = vec![String::new(); p.units.len()];
        for u in 0..p.units.len() {
            let path = &p.units[u].path;
            if !p.units[u].library {
                let bytes = std::fs::read(Path::new(dir).join(&**path)).unwrap_or_default();
                sources[u] = String::from_utf8_lossy(&bytes).into_owned();
            } else if to.is_some() {
                let here = sites.iter().map(|s| s.join(&**path)).chain([Path::new(dir).join(&**path)]);
                let here = || here.filter_map(|f| std::fs::read_to_string(f).ok()).next();
                sources[u] = texts.get(&**path).cloned().or_else(here).unwrap_or_default();
            }
        }
        let lines: usize = own.iter().map(|u| sources[*u].lines().count()).sum();
        for class in &ancestors {
            println!("{class}: {}", p.ruby_ancestors(class));
        }
        if let Some((file, line)) = at.as_deref().and_then(|a| a.rsplit_once(':')) {
            for u in own.iter().copied().filter(|u| *p.units[*u].path == *file) {
                for (i, site) in p.units[u].calls.iter().enumerate() {
                    if place(&sources[u], site.span.0).0.to_string() == line {
                        println!("{:?}\n{}", answers[u][i].target, p.explain(u as u32, i));
                    }
                }
            }
            return;
        }
        if let Some(file) = &to {
            dump(&file.replace("{}", &title), p, &sources, &own, answers);
        }
        let mut n = Count::default();
        let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
        let mut samples = Vec::new();
        for u in own {
            for (site, a) in p.units[u].calls.iter().zip(&answers[u]) {
                let reason = reason(p, a);
                let wanted = why.as_ref().is_none_or(|w| *w == reason);
                let column = match reason.as_str() {
                    "Repo" => Some(0),
                    "Library" => Some(1),
                    "Observed" => Some(2),
                    "OneOf" => Some(3),
                    _ => None,
                };
                n.0[6] += 1;
                n.0[5] += usize::from(a.path.is_some());
                match column {
                    Some(column) => n.0[column] += 1,
                    None => {
                        n.0[4] += usize::from(a.likely.is_some());
                        *reasons.entry(reason).or_default() += 1;
                        if names > 0 && wanted {
                            let name = called(&site.callee).unwrap_or("?");
                            *missed.entry(name.to_owned()).or_default() += 1;
                        }
                    }
                }
                if show > 0 && wanted {
                    let text = sources[u].get(site.span.0 as usize..site.span.1 as usize);
                    let text: String = text.unwrap_or("").chars().take(70).collect();
                    samples.push(format!(
                        "{}:{}  {}  =>  {}",
                        p.units[u].path,
                        place(&sources[u], site.span.0).0,
                        text.replace('\n', " "),
                        p.name(&a.target)
                    ));
                }
            }
        }
        let mut reasons: Vec<_> = reasons.into_iter().collect();
        reasons.sort_by_key(|r| std::cmp::Reverse(r.1));
        let reasons: Vec<_> = reasons.iter().map(|(k, v)| format!("{k} {:.0}", n.share(*v))).collect();
        println!(
            "{}  {}  [{lines} lines, read {read_time:.1}s, calls {linked:.1}s, again {again:.1}s, {} MB]",
            n.row(&title),
            reasons.join(", "),
            peak()
        );
        for (all, one) in sum.0.iter_mut().zip(n.0) {
            *all += one;
        }
        let step = (samples.len() / show.max(1)).max(1);
        for s in samples.iter().step_by(step).take(show) {
            println!("    {s}");
        }
    }
    println!("{}", sum.row(&format!("ALL ({})", dirs.len())));
    let mut missed: Vec<_> = missed.into_iter().collect();
    missed.sort_by_key(|m| std::cmp::Reverse(m.1));
    for (name, n) in missed.iter().take(names) {
        print!("{name} {n}, ");
    }
}
