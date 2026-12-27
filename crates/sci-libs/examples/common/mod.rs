//! What a file calls, by the names its imports give, and which function that is.
#![allow(dead_code)]
use sci_libs::api::{full, last, Entry};
use sci_libs::installed::Places;
use sci_libs::shelf::Shelves;
use sci_uast::{Kind, Lang, NodeId, Role, Tree};
use std::collections::HashMap;
use std::path::Path;

/// `alias -> module.name`
pub fn imports(tree: &Tree) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for n in 0..tree.nodes.len() as NodeId {
        if tree.node(n).kind != Kind::Import {
            continue;
        }
        let module = tree.name(n).trim_start_matches("node:").replace(['/', '\\'], ".").replace("::", ".");
        let mut named = false;
        for i in tree.children(n).filter(|c| tree.node(*c).kind == Kind::ImportName) {
            named = true;
            let own = tree.name(i);
            let alias = tree.child(i, Role::Target).map_or(own, |t| tree.name(t));
            let whole = if matches!(own, "*" | "default") { module.clone() } else { format!("{module}.{own}") };
            out.insert(alias.to_owned(), whole);
        }
        if !named && tree.lang == Lang::Go {
            let last = module.rsplit('.').find(|p| !(p.starts_with('v') && p[1..].parse::<u32>().is_ok())).unwrap_or("").to_owned();
            out.insert(last, module);
        }
    }
    out
}

fn path(tree: &Tree, n: NodeId) -> Option<String> {
    let own = tree.name(n);
    match tree.node(n).kind {
        Kind::Name => Some(own.to_owned()),
        Kind::Member => Some(match tree.child(n, Role::Object).and_then(|o| path(tree, o)) {
            Some(o) => format!("{o}.{own}"),
            None => format!("?.{own}"),
        }),
        _ => None,
    }
}

/// Full names of what is called below `at`; `?.name` when the receiver is a value.
pub fn calls(tree: &Tree, at: NodeId, imports: &HashMap<String, String>) -> Vec<String> {
    let callees = tree.subtree(at).filter(|n| tree.node(*n).kind == Kind::Call).filter_map(|n| tree.child(n, Role::Callee));
    callees
        .filter_map(|c| path(tree, c))
        .map(|p| {
            let p = p.replace("::", ".").replace('\\', ".");
            let p = p.trim_start_matches('.');
            let (first, rest) = p.split_once('.').unwrap_or((p, ""));
            let known = imports.get(first);
            let first_whole = known.map_or(first, String::as_str);
            // A value, or a class named as it is.
            let class = first.starts_with(char::is_uppercase) || first.starts_with("std") || matches!(first, "core" | "alloc");
            match (rest.is_empty(), known.is_some() || class) {
                (true, _) => first_whole.to_owned(),
                (false, true) => format!("{first_whole}.{rest}"),
                (false, false) => format!("?.{}", p.rsplit('.').next().unwrap_or(p)),
            }
        })
        .collect()
}

/// The packages `bench/v4/libs/fetch.py` fetched.
pub fn places(installed: &Path) -> Places {
    Places {
        python: vec![installed.join("python/site-packages")],
        go: vec![installed.join("go/pkg/mod")],
        rust: vec![installed.join("rust/registry/src/index.crates.io-0")],
        ruby: vec![installed.join("ruby/gems")],
        csharp: vec![installed.join("csharp/packages")],
        include: vec![installed.join("c/root/usr/include")],
        lists: Some(installed.join("c/lists")),
    }
}

/// Whether `label`, as the call graph or the source writes it, is this function.
pub fn right(label: &str, e: &Entry) -> bool {
    // Addresses of documentation pages are in lower case.
    let (whole, label) = (full(e).to_lowercase(), &label.to_lowercase());
    if *label == whole {
        return true;
    }
    let (above, own) = label.rsplit_once('.').unwrap_or(("", label));
    if own != e.last().to_lowercase() {
        return false;
    }
    let holder = |s: &str| s.rsplit('.').next().unwrap_or("").to_owned();
    let root = |s: &str| s.split('.').next().unwrap_or("").replace('-', "_").to_lowercase();
    let class = whole.rsplit_once('.').map_or("", |x| x.0);
    // A value whose type is not written, a name imported on its own.
    above == "?" && e.name.contains('.') || above.is_empty() && !e.name.contains('.') || holder(above) == holder(class) || !above.is_empty() && above != "?" && root(label) == root(&whole)
}

pub struct Index(HashMap<String, Vec<Entry>>);

impl Index {
    pub fn new(shelves: &Shelves) -> Self {
        let mut out: HashMap<String, Vec<Entry>> = HashMap::new();
        for doc in 0..shelves.len() {
            let e = shelves.entry(doc as u32);
            out.entry(e.last().to_lowercase()).or_default().push(Entry { does: vec![], does_meaning: None, ..e });
        }
        Self(out)
    }

    /// Said in the same words as one that is right.
    pub fn twin(&self, label: &str, e: &Entry) -> bool {
        let same = self.0.get(&e.last().to_lowercase()).into_iter().flatten().filter(|t| !t.about.is_empty() && t.about == e.about);
        last(label).to_lowercase() == e.last().to_lowercase() && same.clone().any(|t| right(label, t))
    }

    pub fn holds(&self, label: &str) -> bool {
        self.0.get(&last(label).to_lowercase()).is_some_and(|l| l.iter().any(|e| right(label, e)))
    }
}
