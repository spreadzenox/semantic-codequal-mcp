//! The two questions the reuse benchmark asks.
//!
//!     reuse dump <repo>            one JSON line per file: functions, exact call targets, imports
//!     reuse check <repo> <file>    stdin = the proposed content of <file>: which new functions
//!                                  already exist? One JSON object; used by bench/v4/hook
//!     reuse score <repos> <queries.json>   raw numbers of `check` on a search bench, to set its threshold
#![allow(clippy::useless_conversion)]
use sci_find::{terms, Index, Weights};
use sci_resolve::{read, rules, Id, Project, Target};
use sci_uast::{flag, Kind, NodeId, Role, Tree};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

/// A draft smaller than this says too little to be compared.
const SMALL: u32 = 30;
/// The best answer is shown when `share of it found in the draft` x `its lead on the second,
/// at most 2` reaches this. Set on drafts
/// (bench/v4/calibrate.py).
const SURE: f32 = 0.3;
/// Other answers are shown beside it from this share.
const ALSO: f32 = 0.15;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if p.is_symlink()
            || matches!(name.as_str(), ".git" | "node_modules" | "vendor" | ".venv")
        {
            continue;
        }
        if p.is_dir() {
            walk(&p, out);
        } else if sci_langs::lang_of(&name, "").is_some() {
            out.push(p);
        }
    }
}

struct Repo {
    trees: Vec<Tree>,
    sources: Vec<String>,
    project: Project,
    answers: Vec<Vec<sci_resolve::Answer>>,
}

/// `replace`: content that stands for the file on disk.
fn load(dir: &Path, replace: Option<(&str, &str)>) -> Repo {
    let mut files = Vec::new();
    walk(dir, &mut files);
    let mut rel: Vec<String> = files
        .iter()
        .map(|f| f.strip_prefix(dir).unwrap().to_string_lossy().into_owned())
        .collect();
    if let Some((path, _)) = replace {
        if !rel.iter().any(|r| r == path) {
            rel.push(path.to_owned());
        }
    }
    let all: HashSet<&str> = rel.iter().map(String::as_str).collect();
    let (mut trees, mut sources, mut units) = (Vec::new(), Vec::new(), Vec::new());
    for path in &rel {
        let source = match replace {
            Some((p, text)) if p == path => text.to_owned(),
            _ => match std::fs::read_to_string(dir.join(path)) {
                Ok(s) => s,
                Err(_) => continue,
            },
        };
        let Some(tree) = sci_langs::read(path, &source) else {
            continue;
        };
        let module = (rules::of(tree.lang).module_of)(path, &all);
        units.push(read(&tree, &source, path, &module, false));
        trees.push(tree);
        sources.push(source);
    }
    let mut project = Project::new(units);
    let answers = project.resolve();
    Repo {
        trees,
        sources,
        project,
        answers,
    }
}

impl Repo {
    /// The named function a lambda or a nested function is written in.
    fn top(&self, unit: usize, mut f: u32) -> u32 {
        while let Some(o) = self.project.units[unit].functions[f as usize].outer {
            f = o;
        }
        f
    }

    fn line(&self, unit: usize, at: u32) -> usize {
        self.sources[unit].as_bytes()[..at as usize]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    }

    fn body(&self, unit: usize, node: NodeId) -> Option<(u32, u32)> {
        let t = &self.trees[unit];
        t.child(node, Role::Body)
            .map(|b| (t.node(b).start, t.node(b).end))
    }

    fn at(&self, id: Id) -> Value {
        let u = &self.project.units[id.unit as usize];
        let f = self.project.function(id);
        json!({"kind": "function", "file": &*u.path, "path": &*f.path,
               "line": self.line(id.unit as usize, f.span.0)})
    }

    fn target(&self, t: &Target) -> Value {
        match t {
            Target::Function(id) => self.at(*id),
            Target::Class(id) => json!({"kind": "class",
                "file": &*self.project.units[id.unit as usize].path,
                "path": &*self.project.class(*id).path}),
            Target::Library(n) => json!({"kind": "library", "path": &**n}),
            Target::OneOf(list) => {
                json!({"kind": "one-of", "of": list.iter().map(|t| self.target(t)).collect::<Vec<_>>()})
            }
            Target::Unknown(w) => json!({"kind": "unknown", "why": format!("{w:?}")}),
        }
    }
}

fn dump(dir: &Path) {
    let r = load(dir, None);
    for (i, u) in r.project.units.iter().enumerate() {
        let (tree, source) = (&r.trees[i], &r.sources[i]);
        let mut calls: BTreeMap<u32, Vec<Value>> = BTreeMap::new();
        for (site, a) in u.calls.iter().zip(&r.answers[i]) {
            let Some(caller) = site.caller else { continue };
            let mut v = r.target(&a.target);
            v["span"] = json!([site.span.0, site.span.1]);
            v["observed"] = json!(a.observed);
            if let Some(id) = a.likely {
                v["likely"] = r.at(id);
            }
            calls.entry(r.top(i, caller)).or_default().push(v);
        }
        let mut functions = Vec::new();
        for (n, f) in u.functions.iter().enumerate() {
            if f.outer.is_some() || f.name.is_empty() {
                continue;
            }
            let node = tree.node(f.node);
            let statements = tree
                .subtree(f.node)
                .filter(|x| {
                    let role = tree.node(*x).role;
                    role == Role::Child || role == Role::Body
                })
                .count();
            functions.push(json!({
                "path": &*f.path, "name": &*f.name, "span": [f.span.0, f.span.1],
                "lines": [r.line(i, f.span.0), r.line(i, f.span.1)],
                "body": r.body(i, f.node), "nodes": node.size, "statements": statements,
                "method": node.is(flag::METHOD), "constructor": node.is(flag::CONSTRUCTOR),
                "accessor": node.is(flag::ACCESSOR), "declaration": node.is(flag::DECLARATION),
                "private": node.is(flag::PRIVATE), "fixture": f.fixture,
                "decorated": tree.child(f.node, Role::Decorator).is_some(),
                "params": f.params.iter().map(|p| p.name.to_string()).collect::<Vec<_>>(),
                "calls": calls.remove(&(n as u32)).unwrap_or_default(),
            }));
        }
        let imports: Vec<Value> = (0..tree.nodes.len() as NodeId)
            .filter(|n| tree.node(*n).kind == Kind::Import)
            .map(|n| {
                let names: Vec<Value> = tree
                    .children(n)
                    .map(|c| json!({"name": tree.name(c), "span": [tree.node(c).start, tree.node(c).end],
                        "alias": tree.child(c, Role::Target).map(|t| tree.name(t))}))
                    .collect();
                json!({"module": tree.name(n), "span": [tree.node(n).start, tree.node(n).end], "names": names})
            })
            .collect();
        println!(
            "{}",
            json!({"file": &*u.path, "lang": tree.lang.word(), "lines": source.lines().count(),
                   "functions": functions, "imports": imports})
        );
    }
}

struct Seen {
    docs: Vec<terms::Terms>,
    who: Vec<(usize, NodeId)>,
    index: Index,
    seen: HashMap<u64, u32>,
}

impl Seen {
    fn new(trees: &[Tree], sources: &[String]) -> Self {
        let (mut docs, mut who, mut seen) = (Vec::new(), Vec::new(), HashMap::new());
        for (i, t) in trees.iter().enumerate() {
            for f in t.functions() {
                if t.name(f).is_empty() || t.node(f).size < SMALL {
                    continue;
                }
                let d = terms::of(t, f, t.name(f), &sources[i]);
                for (term, _, _) in &d {
                    *seen.entry(u64::from(*term)).or_insert(0) += 1;
                }
                docs.push(d);
                who.push((i, f));
            }
        }
        let index = Index::new(&docs, Weights::default());
        Self {
            docs,
            who,
            index,
            seen,
        }
    }

    fn weight(&self, terms: &terms::Terms, of: impl Fn(&u64) -> bool) -> f32 {
        let n = self.docs.len() as f32;
        terms
            .iter()
            .map(|(t, _, _)| u64::from(*t))
            .filter(|t| of(t))
            .map(|t| (n / (1.0 + self.seen.get(&t).copied().unwrap_or(0) as f32)).max(1.0).ln())
            .sum()
    }

    /// Share of the existing function found in the draft, and of the draft in the function.
    fn cover(&self, draft: &terms::Terms, doc: usize) -> (f32, f32) {
        let mine: HashSet<u64> = draft.iter().map(|t| u64::from(t.0)).collect();
        let both = self.weight(&self.docs[doc], |t| mine.contains(t));
        (
            both / self.weight(&self.docs[doc], |_| true).max(0.01),
            both / self.weight(draft, |_| true).max(0.01),
        )
    }
}

fn is_test(path: &str) -> bool {
    path.split(['/', '\\']).any(|p| {
        let p = p.to_lowercase();
        matches!(p.as_str(), "test" | "tests" | "spec" | "specs" | "__tests__" | "testing" | "e2e")
            || p.starts_with("test_")
            || p.contains("_test.")
            || p.contains(".test.")
            || p.contains(".spec.")
            || p.contains("_spec.")
            || p.starts_with("conftest")
    })
}

fn check(dir: &Path, file: &str, content: &str) -> Value {
    let old = std::fs::read_to_string(dir.join(file)).unwrap_or_default();
    let Some(new_tree) = sci_langs::read(file, content) else {
        return json!({"new": [], "refuse": false});
    };
    let size = |t: &Tree, f: NodeId| {
        t.child(f, Role::Body)
            .map_or(0, |b| t.node(b).size)
    };
    let mut before: HashMap<String, u32> = HashMap::new();
    if let Some(t) = sci_langs::read(file, &old) {
        for f in t.functions() {
            let slot = before.entry(t.name(f).to_owned()).or_insert(0);
            *slot = (*slot).max(size(&t, f));
        }
    }
    // New, or an empty body being filled.
    let is_new = |name: &str, now: u32| match before.get(name) {
        None => true,
        Some(was) => *was <= 12 && now > 2 * was,
    };
    let any = new_tree.functions().any(|f| {
        !new_tree.name(f).is_empty() && new_tree.node(f).size >= SMALL && is_new(new_tree.name(f), size(&new_tree, f))
    });
    if !any {
        return json!({"new": [], "refuse": false});
    }
    let r = load(dir, Some((file, content)));
    let s = Seen::new(&r.trees, &r.sources);
    let me = r.project.units.iter().position(|u| &*u.path == file).unwrap();
    // Who calls whom, by (unit, function), nested functions counted with the outer one.
    let mut calls: HashMap<(usize, u32), HashSet<(usize, u32)>> = HashMap::new();
    for (i, u) in r.project.units.iter().enumerate() {
        for (site, a) in u.calls.iter().zip(&r.answers[i]) {
            let (Some(c), Target::Function(id)) = (site.caller, &a.target) else {
                continue;
            };
            calls
                .entry((i, r.top(i, c)))
                .or_default()
                .insert((id.unit as usize, r.top(id.unit as usize, id.item)));
        }
    }
    let number: HashMap<(usize, NodeId), u32> = r
        .project
        .units
        .iter()
        .enumerate()
        .flat_map(|(i, u)| u.functions.iter().enumerate().map(move |(n, f)| ((i, f.node), n as u32)))
        .collect();
    let mut out = Vec::new();
    for (n, f) in r.project.units[me].functions.iter().enumerate() {
        let t = &r.trees[me];
        if f.outer.is_some() || f.name.is_empty() || t.node(f.node).size < SMALL || !is_new(&f.name, size(t, f.node)) {
            continue;
        }
        let draft = terms::of(t, f.node, &f.name, content);
        let none = HashSet::new();
        let called = calls.get(&(me, n as u32)).unwrap_or(&none);
        let found = s.index.search(&draft, 40, |d| {
            let (u, node) = s.who[d as usize];
            let Some(k) = number.get(&(u, node)) else { return false };
            let k = r.top(u, *k);
            let path = &*r.project.units[u].path;
            (u, k) != (me, n as u32)
                && (is_test(file) || !is_test(path))
                && !called.contains(&(u, k))
                && !calls.get(&(u, k)).is_some_and(|c| c.contains(&(me, n as u32)))
        });
        let lead = match &found[..] {
            [a, b, ..] => (a.1 / b.1).min(2.0),
            _ => 2.0,
        };
        let sure = found
            .first()
            .map_or(0.0, |(d, _)| s.cover(&draft, *d as usize).0 * lead);
        let mut hits = Vec::new();
        for (d, score) in found.iter().take(3) {
            let (covers, share) = s.cover(&draft, *d as usize);
            if sure < SURE || (!hits.is_empty() && covers < ALSO) {
                break;
            }
            let (u, node) = s.who[*d as usize];
            let x = r.trees[u].node(node);
            hits.push(json!({"file": &*r.project.units[u].path, "name": r.trees[u].name(node),
                "line": r.line(u, x.start), "covers": covers, "share": share, "score": score,
                "source": &r.sources[u][x.start as usize..x.end as usize]}));
        }
        let near: Vec<Value> = found
            .iter()
            .take(10)
            .map(|(d, score)| {
                let (u, node) = s.who[*d as usize];
                let (covers, share) = s.cover(&draft, *d as usize);
                json!([&*r.project.units[u].path, r.trees[u].name(node), covers, share, score])
            })
            .collect();
        out.push(json!({"function": &*f.path, "sure": sure, "existing": hits, "near": near}));
    }
    let refuse = out.iter().any(|o| !o["existing"].as_array().unwrap().is_empty());
    json!({"new": out, "refuse": refuse})
}

/// For each question: rank and cover of the known answer, and the best cover of any other function.
fn score(root: &Path, queries: &str) {
    let queries: Vec<Value> = serde_json::from_str(queries).unwrap();
    let mut by: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for q in &queries {
        by.entry(q["repo"].as_str().unwrap().into()).or_default().push(q);
    }
    for (repo, list) in by {
        let r = load(&root.join(&repo), None);
        let s = Seen::new(&r.trees, &r.sources);
        for q in list {
            let code = q["code"].as_str().unwrap();
            let t = sci_langs::read(&format!("draft.{}", q["ext"].as_str().unwrap()), code).unwrap();
            let Some(f) = t.functions().max_by_key(|f| t.node(*f).size) else { continue };
            let draft = terms::of(&t, f, t.name(f), code);
            let found: Vec<Value> = s
                .index
                .search(&draft, 40, |d| !is_test(&r.project.units[s.who[d as usize].0].path))
                .iter()
                .enumerate()
                .map(|(rank, (d, score))| {
                    let (u, node) = s.who[*d as usize];
                    let (covers, share) = s.cover(&draft, *d as usize);
                    let (file, name) = (&*r.project.units[u].path, r.trees[u].name(node));
                    let hit = q["file"] == file && q["name"] == name;
                    json!({"rank": rank + 1, "hit": hit, "file": file, "name": name,
                           "covers": covers, "share": share, "score": score})
                })
                .collect();
            println!("{}", json!({"repo": repo, "name": q["name"], "found": found}));
        }
    }
}

fn main() {
    // The resolver recurses deeply on some repositories.
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn run() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["dump", dir] => dump(Path::new(dir)),
        ["check", dir, file] => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).unwrap();
            println!("{}", check(Path::new(dir), file, &text));
        }
        ["score", root, queries] => score(Path::new(root), &std::fs::read_to_string(queries).unwrap()),
        _ => panic!("reuse dump <repo> | check <repo> <file> | score <repos> <queries.json>"),
    }
}
