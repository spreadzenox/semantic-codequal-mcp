//! What one correction has to know of the rest of the project: who uses a
//! name, which classes extend which, which file imports which.
use sci_engine::pair::Text;
use sci_engine::{Engine, State};
use sci_resolve::rules::{self, Rules};
use sci_resolve::unit::{ClassDecl, Ex, FnDecl, Owner, Unit};
use sci_uast::{Kind, Lang, NodeId, Role};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

pub struct Project<'e> {
    engine: &'e Engine,
    pub paths: Vec<String>,
    units: Vec<Unit>,
    at: HashMap<String, usize>,
    modules: HashMap<String, Vec<usize>>,
    /// Classes that name `.0` among their bases.
    children: HashMap<String, HashSet<String>>,
    bases: HashMap<String, HashSet<String>>,
    methods: HashSet<(String, String)>,
    /// Unit and place in it of the functions of a name.
    functions: HashMap<String, Vec<(usize, usize)>>,
    classes: HashMap<String, Vec<(usize, usize)>>,
    /// Go: how a file imports the package of this name.
    pub packages: RefCell<HashMap<String, String>>,
    texts: RefCell<HashMap<String, Rc<Option<Text>>>>,
    /// Names of the functions written so far, and where they are seen.
    given: RefCell<HashSet<(String, String)>>,
    /// Files that hold a word.
    words: HashMap<u64, Vec<u32>>,
}

fn key(word: &str) -> u64 {
    let mut h = DefaultHasher::new();
    word.hash(&mut h);
    h.finish()
}

pub fn words(source: &str) -> impl Iterator<Item = &str> {
    source.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).filter(|w| !w.is_empty())
}

pub fn last(ex: &Ex) -> Option<&str> {
    match ex {
        Ex::Name(n) | Ex::Implicit(_, n) | Ex::Within(_, n, _) | Ex::Import(_, Some(n)) | Ex::Member(_, n) => Some(n),
        Ex::Import(m, None) => m.rsplit(['.', '/', '\\']).next(),
        Ex::Inst(of, _) | Ex::Given(of, _) | Ex::Index(of, _) => last(of),
        _ => None,
    }
}

impl<'e> Project<'e> {
    pub fn new(engine: &'e Engine, state: &State) -> Self {
        let units = engine.units(state);
        let mut out = Self {
            engine,
            paths: state.files.iter().map(|f| f.path.clone()).collect(),
            at: HashMap::new(),
            modules: HashMap::new(),
            children: HashMap::new(),
            bases: HashMap::new(),
            methods: HashSet::new(),
            functions: HashMap::new(),
            classes: HashMap::new(),
            packages: RefCell::default(),
            given: RefCell::default(),
            texts: RefCell::default(),
            words: HashMap::new(),
            units,
        };
        for (i, unit) in out.units.iter().enumerate() {
            out.at.insert(unit.path.to_string(), i);
            out.modules.entry(unit.module.to_string()).or_default().push(i);
            for (j, class) in unit.classes.iter().enumerate() {
                out.classes.entry(class.name.to_string()).or_default().push((i, j));
                for base in &class.bases {
                    let name = match base {
                        Ex::Class(c) => Some(&*unit.classes[*c as usize].name),
                        other => last(other),
                    };
                    if let Some(name) = name {
                        out.children.entry(name.into()).or_default().insert(class.name.to_string());
                        out.bases.entry(class.name.to_string()).or_default().insert(name.into());
                    }
                }
            }
            for (j, f) in unit.functions.iter().enumerate() {
                out.functions.entry(f.name.to_string()).or_default().push((i, j));
                let owner = match &f.owner {
                    Owner::Class(c) => Some(&*unit.classes[*c as usize].name),
                    Owner::Named(ex) => match ex {
                        Ex::Class(c) => Some(&*unit.classes[*c as usize].name),
                        other => last(other),
                    },
                    Owner::None | Owner::Inside(_) => None,
                };
                if let Some(owner) = owner {
                    out.methods.insert((owner.into(), f.name.to_string()));
                }
            }
        }
        for (i, path) in out.paths.iter().enumerate() {
            let Ok(bytes) = std::fs::read(engine.root().join(path)) else { continue };
            for word in words(&String::from_utf8_lossy(&bytes)) {
                let list = out.words.entry(key(word)).or_default();
                if list.last() != Some(&(i as u32)) {
                    list.push(i as u32);
                }
            }
        }
        out
    }

    pub fn text(&self, path: &str) -> Rc<Option<Text>> {
        if let Some(text) = self.texts.borrow().get(path) {
            return text.clone();
        }
        let source = std::fs::read(self.engine.root().join(path)).ok().and_then(|b| String::from_utf8(b).ok());
        let text = Rc::new(source.and_then(|s| Text::read(path, s)));
        self.texts.borrow_mut().insert(path.to_owned(), text.clone());
        text
    }

    /// Is there such a file next to the sources, read or not?
    pub fn exists(&self, path: &str) -> bool {
        self.engine.root().join(path).exists()
    }

    /// The nearest directory above `path` that holds one of these files.
    pub fn package(&self, path: &str, manifests: &[&str]) -> Option<String> {
        let mut dir = path;
        while let Some((up, _)) = dir.rsplit_once('/').or(Some(("", ""))).filter(|_| !dir.is_empty()) {
            let holds = |m: &&str| match m.strip_prefix('*') {
                Some(end) => std::fs::read_dir(self.engine.root().join(up)).is_ok_and(|mut all| {
                    all.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().ends_with(end)))
                }),
                None => self.exists(format!("{up}/{m}").trim_start_matches('/')),
            };
            if manifests.iter().any(holds) {
                return Some(up.to_owned());
            }
            dir = up;
        }
        None
    }

    /// Files where the word is written.
    pub fn holding(&self, word: &str) -> impl Iterator<Item = &str> {
        self.words.get(&key(word)).into_iter().flatten().map(|i| self.paths[*i as usize].as_str())
    }

    pub fn unit(&self, path: &str) -> Option<&Unit> {
        self.at.get(path).map(|i| &self.units[*i])
    }

    /// The only class of this name.
    pub fn class(&self, name: &str) -> Option<(&Unit, &ClassDecl)> {
        let [(i, j)] = self.classes.get(name)?[..] else { return None };
        Some((&self.units[i], &self.units[i].classes[j]))
    }

    /// Nothing has this name where a new function of `text` is seen, not even
    /// one of another correction: they may be applied together.
    pub fn vacant(&self, text: &Text, name: &str) -> bool {
        let near = |p: &str| text.tree.lang == Lang::Go && directory(p) == directory(&text.path);
        !self.holding(name).any(near) && !self.given.borrow().contains(&(place(text), name.to_owned()))
    }

    pub fn give(&self, path: &str, name: &str) {
        if let Some(text) = self.text(path).as_ref() {
            self.given.borrow_mut().insert((place(text), name.to_owned()));
        }
    }

    pub fn twice(&self, class: &str) -> bool {
        self.classes.get(class).is_some_and(|c| c.len() > 1)
    }

    pub fn named(&self, name: &str) -> impl Iterator<Item = (&Unit, &FnDecl)> {
        self.functions.get(name).into_iter().flatten().map(|(i, j)| (&self.units[*i], &self.units[*i].functions[*j]))
    }

    fn rules(&self, path: &str) -> Option<(&Unit, Rules)> {
        let unit = self.unit(path)?;
        Some((unit, rules::of(unit.lang)))
    }

    /// The file a module written in `path` stands for.
    pub fn file_of(&self, path: &str, written: &str) -> Option<&str> {
        let (unit, rules) = self.rules(path)?;
        if matches!(unit.lang, Lang::JavaScript | Lang::TypeScript) {
            return self.script(path, written);
        }
        let all = (rules.candidates)(&unit.module, path, written);
        all.iter().find_map(|m| self.modules.get(m)).map(|units| &*self.units[units[0]].path)
    }

    /// The file `./a`, `../a/index.js` or `@/a` is, seen from `path`. Looked
    /// for among the files: a cycle that is not seen breaks the program.
    fn script(&self, path: &str, written: &str) -> Option<&str> {
        const ENDS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];
        let bare = written.rsplit_once('.').filter(|(b, e)| ENDS.contains(e) && !b.is_empty()).map_or(written, |(b, _)| b);
        let file = |stem: &str| {
            let tries = ENDS.iter().map(|e| format!("{stem}.{e}")).chain(ENDS.iter().map(|e| format!("{stem}/index.{e}").trim_start_matches('/').to_owned()));
            std::iter::once(stem.to_owned()).chain(tries).find_map(|p| self.at.get_key_value(&p)).map(|(p, _)| p.as_str())
        };
        if written.starts_with('.') {
            let join = |written: &str| {
                let mut parts: Vec<&str> = directory(path).split('/').filter(|p| !p.is_empty()).collect();
                for part in written.split('/') {
                    match part {
                        "." | "" => {}
                        ".." => drop(parts.pop()),
                        other => parts.push(other),
                    }
                }
                parts.join("/")
            };
            // `./a.service` has no ending.
            return file(&join(written)).or_else(|| file(&join(bare)));
        }
        // A name of the project for one of its folders.
        let (_, inside) = bare.split_once('/').filter(|(first, _)| matches!(*first, "@" | "~" | "#" | "$" | "src" | "app" | "@app" | "@src" | "~~" | "$lib"))?;
        let mut found = self.at.keys().filter(|p| {
            let stem = p.rsplit_once('.').map_or(p.as_str(), |(s, _)| s);
            let stem = stem.strip_suffix("/index").unwrap_or(stem);
            stem.strip_suffix(inside).is_some_and(|before| before.is_empty() || before.ends_with('/'))
        });
        found.next().filter(|_| found.next().is_none()).map(String::as_str)
    }

    /// Files imported by the top level of `path`.
    fn imports(&self, path: &str) -> Vec<&str> {
        let text = self.text(path);
        let Some(text) = text.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        for id in 0..text.tree.nodes.len() as NodeId {
            if text.tree.node(id).kind != Kind::Import {
                continue;
            }
            let module = text.tree.name(id);
            out.extend(self.file_of(path, module));
            // `from package import module`
            for name in text.tree.children(id) {
                out.extend(self.file_of(path, &format!("{module}.{}", text.tree.name(name)).replace("..", ".")));
            }
        }
        out
    }

    /// Would loading `from` load `to`?
    pub fn reaches(&self, from: &str, to: &str) -> bool {
        let mut seen = HashSet::new();
        let mut stack = vec![from.to_owned()];
        while let Some(path) = stack.pop() {
            if path == to {
                return true;
            }
            if seen.insert(path.clone()) {
                stack.extend(self.imports(&path).into_iter().map(str::to_owned));
            }
        }
        false
    }

    /// Classes below `class`, by name: two classes of one name count as one.
    pub fn below(&self, class: &str) -> HashSet<String> {
        closure(&self.children, class)
    }

    pub fn above(&self, class: &str) -> HashSet<String> {
        closure(&self.bases, class)
    }

    pub fn defines(&self, class: &str, method: &str) -> bool {
        self.methods.contains(&(class.to_owned(), method.to_owned()))
    }

    /// May a call of `method` on an object of `class` run another function?
    pub fn overridden(&self, class: &str, method: &str) -> bool {
        self.below(class).iter().any(|c| self.defines(c, method))
    }

    /// What a name of the top level of `path` stands for, wherever it is read.
    pub fn meaning(&self, path: &str, name: &str) -> Meaning {
        let Some(unit) = self.unit(path) else { return Meaning::Unknown };
        let Some((_, ex)) = unit.exports.iter().rev().find(|(n, _)| **n == *name) else {
            return if unit.stars.is_empty() { Meaning::Outside } else { Meaning::Unknown };
        };
        match ex {
            Ex::Import(module, what) => {
                let what = what.as_deref().unwrap_or("");
                match self.file_of(path, module) {
                    Some(file) => Meaning::Of(file.into(), what.into()),
                    // `./x` is not the same file from two folders.
                    None if module.starts_with('.') => Meaning::Unknown,
                    None => Meaning::Of(module.to_string(), what.into()),
                }
            }
            _ => Meaning::Of(path.into(), name.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// Built into the language, or shared by a package.
    Outside,
    Of(String, String),
    Unknown,
}

pub fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// A package of Go is one place.
fn place(text: &Text) -> String {
    if text.tree.lang == Lang::Go { directory(&text.path) } else { &text.path }.to_owned()
}

fn closure(edges: &HashMap<String, HashSet<String>>, from: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut stack = vec![from];
    while let Some(at) = stack.pop() {
        for next in edges.get(at).into_iter().flatten() {
            if out.insert(next.clone()) {
                stack.push(next);
            }
        }
    }
    out.remove(from);
    out
}

/// The names of `node` that come from outside of it.
pub fn free(text: &Text, roots: &[NodeId], bound: &HashSet<String>) -> HashSet<String> {
    let mut out = HashSet::new();
    for root in roots {
        for id in text.tree.subtree(*root) {
            let n = text.tree.node(id);
            if n.kind == Kind::Name || n.kind == Kind::Type && n.role != Role::TypeParam {
                for word in words(text.tree.name(id)).filter(|w| !bound.contains(*w)) {
                    out.insert(word.to_owned());
                }
            }
        }
    }
    out
}
