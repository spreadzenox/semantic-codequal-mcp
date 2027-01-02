//! What one correction has to know of the rest of the project: who uses a
//! name, which classes extend which, which file imports which.
use crate::place::Links;
use crate::Edit;
use sci_engine::calls::Calls;
use sci_engine::pair::Text;
use sci_engine::{Engine, State};
use sci_meaning::{Meaning as Sense, Parts};
use sci_resolve::rules::{self, Rules};
use sci_resolve::unit::{ClassDecl, Ex, FnDecl, Owner, Unit};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role};
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

pub struct Project<'e> {
    engine: &'e Engine,
    state: State,
    /// Who calls what, by family of languages: only made when a name goes.
    calls: RefCell<Vec<(Lang, Rc<Calls>)>>,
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
    /// The unit that a path written from a folder of the project names: `@/a/b`, by `a/b`.
    aliased: RefCell<HashMap<String, Option<usize>>>,
    /// The files that the top of each file imports.
    imported: RefCell<HashMap<String, Rc<Vec<String>>>>,
    /// Files whose lines end with `\r\n`: as they are, and where those of [`Self::text`] end so.
    returns: RefCell<HashMap<String, Rc<(String, Vec<usize>)>>>,
    /// Names of the functions written so far, and where they are seen.
    given: RefCell<HashSet<(String, String)>>,
    /// The name that somebody chose for the function to add.
    pub chosen: RefCell<Option<crate::Head>>,
    /// Those that the code does not say, for the function being written.
    pub asked: RefCell<Vec<String>>,
    /// Files that hold a word.
    words: HashMap<u64, Vec<u32>>,
    links: OnceCell<Links>,
    /// The last question about where something goes, and its answer.
    pub ranked: RefCell<Option<(String, Vec<crate::place::Choice>)>>,
    direct: RefCell<HashMap<String, Rc<Vec<String>>>>,
    loaded: RefCell<HashMap<String, Rc<HashSet<String>>>>,
    macros: RefCell<HashMap<String, Rc<HashMap<String, Vec<String>>>>>,
    senses: RefCell<HashMap<String, Rc<Vec<(NodeId, Sense)>>>>,
    /// Every word of the pages of C#.
    pages: OnceCell<HashSet<String>>,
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
        Self::over(engine, state, &[])
    }

    /// The project as it will be once these files, `(path, text)`, are written.
    pub fn over(engine: &'e Engine, state: &State, files: &[(&str, &str)]) -> Self {
        let mut units = engine.units(state);
        let mut paths: Vec<String> = state.files.iter().map(|f| f.path.clone()).collect();
        let mut texts = HashMap::new();
        for (path, text) in files {
            let Some(record) = sci_engine::record::compute(path, text, "") else { continue };
            paths.extend((!paths.iter().any(|p| p == path)).then(|| (*path).to_owned()));
            let all: HashSet<&str> = paths.iter().map(String::as_str).collect();
            let mut unit = record.unit;
            unit.module = (rules::of(unit.lang).module_of)(path, &all).into();
            units.retain(|u| *u.path != **path);
            units.push(unit);
            texts.insert((*path).to_owned(), Rc::new(Text::read(path, text.replace("\r\n", "\n"))));
        }
        let mut out = Self {
            engine,
            state: state.clone(),
            calls: RefCell::default(),
            paths,
            at: HashMap::new(),
            modules: HashMap::new(),
            children: HashMap::new(),
            bases: HashMap::new(),
            methods: HashSet::new(),
            functions: HashMap::new(),
            classes: HashMap::new(),
            packages: RefCell::default(),
            given: RefCell::default(),
            chosen: RefCell::default(),
            asked: RefCell::default(),
            texts: RefCell::new(texts),
            aliased: RefCell::default(),
            imported: RefCell::default(),
            returns: RefCell::default(),
            words: HashMap::new(),
            links: OnceCell::new(),
            ranked: RefCell::default(),
            direct: RefCell::default(),
            loaded: RefCell::default(),
            macros: RefCell::default(),
            senses: RefCell::default(),
            pages: OnceCell::new(),
            units,
        };
        for (i, unit) in out.units.iter().enumerate() {
            out.at.insert(unit.path.to_string(), i);
            out.modules.entry(unit.module.to_string()).or_default().push(i);
            if let Some(other) = sci_resolve::other_name(unit) {
                out.modules.entry(other).or_default().push(i);
            }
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

    /// The file as it is read here: each of its lines ends with `\n` alone.
    /// [`Self::back`] gives the edits their place in the file.
    pub fn text(&self, path: &str) -> Rc<Option<Text>> {
        if let Some(text) = self.texts.borrow().get(path) {
            return text.clone();
        }
        let mut source = sci_engine::files::text(&self.engine.root().join(path)).ok();
        if let Some(whole) = source.take_if(|s| s.contains("\r\n")) {
            let new = whole.replace("\r\n", "\n");
            let ends = whole.match_indices("\r\n").enumerate().map(|(i, (at, _))| at - i).collect();
            self.returns.borrow_mut().insert(path.to_owned(), Rc::new((whole, ends)));
            source = Some(new);
        }
        let text = Rc::new(source.and_then(|s| Text::read(path, s)));
        self.texts.borrow_mut().insert(path.to_owned(), text.clone());
        text
    }

    /// The file as it is, when `text` is not, and these edits of `text` as edits of it.
    pub fn back(&self, path: &str, edits: Vec<Edit>) -> (Option<Rc<(String, Vec<usize>)>>, Vec<Edit>) {
        let Some(whole) = self.returns.borrow().get(path).cloned() else { return (None, edits) };
        let ends = &whole.1;
        let most = ends.len() * 2 >= whole.0.matches('\n').count();
        let at = |i: usize| i + ends.partition_point(|e| *e < i);
        let edits = edits.into_iter().map(|e| Edit {
            start: at(e.start),
            end: at(e.end),
            text: if most { e.text.replace('\n', "\r\n") } else { e.text },
            path: e.path,
        }).collect();
        (Some(whole), edits)
    }

    /// Do these files all end their lines with `\r\n`?
    pub fn returns(&self, mut paths: impl Iterator<Item = impl AsRef<str>>) -> bool {
        paths.all(|p| self.returns.borrow().contains_key(p.as_ref()))
    }

    /// A file next to the sources, as it is.
    pub fn beside(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.engine.root().join(path)).ok()
    }

    /// C#: does a page call it by its name, `Click="Save_Click"`, `@onclick="Save"`? No code says so.
    /// Listed here, not by `files::others`: a page the build reads is still a page.
    pub fn on_page(&self, lang: Lang, name: &str) -> bool {
        let read = || -> HashSet<String> {
            let mut out = HashSet::new();
            let mut stack = vec![String::new()];
            while let Some(dir) = stack.pop() {
                let here = if dir.is_empty() { self.engine.root().to_path_buf() } else { self.engine.root().join(&dir) };
                let Ok(entries) = std::fs::read_dir(&here) else { continue };
                for entry in entries.flatten() {
                    let fname = entry.file_name().to_string_lossy().into_owned();
                    let rel = if dir.is_empty() { fname.clone() } else { format!("{dir}/{fname}") };
                    if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        let low = fname.to_lowercase();
                        if !low.starts_with('.') && !matches!(low.as_str(), "target" | "obj" | "bin" | "node_modules" | "vendor") {
                            stack.push(rel);
                        }
                    } else if page_file(&rel) {
                        if let Some(s) = self.beside(&rel) {
                            out.extend(words(&s).map(str::to_owned));
                        }
                    }
                }
            }
            out
        };
        lang == Lang::CSharp && self.pages.get_or_init(read).contains(name)
    }

    /// The Java level a build beside `path` says, if it says one.
    pub fn java_level(&self, path: &str) -> Option<u32> {
        let mut dir = directory(path).to_owned();
        loop {
            for f in ["pom.xml", "build.gradle", "build.gradle.kts"] {
                let rel = if dir.is_empty() { f.to_owned() } else { format!("{dir}/{f}") };
                if let Some(n) = self.beside(&rel).and_then(|s| java_in(&s)) {
                    return Some(n);
                }
            }
            if dir.is_empty() {
                return None;
            }
            dir = directory(&dir).to_owned();
        }
    }

    /// Is there a private method of an interface anywhere in the Java of the project?
    pub fn private_interface_method(&self) -> bool {
        self.units.iter().filter(|u| u.lang == Lang::Java).any(|u| {
            let stored = self.text(&u.path);
            let Some(text) = stored.as_ref().as_ref() else { return false };
            let tree = &text.tree;
            (0..tree.nodes.len() as NodeId).any(|id| {
                tree.node(id).kind == Kind::Class && tree.node(id).op == Op::Interface
                    && tree.subtree(id).any(|f| tree.node(f).kind == Kind::Function && tree.node(f).is(flag::PRIVATE))
            })
        })
    }

    /// The pages of a folder, in order.
    pub fn pages(&self, dir: &str) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(self.engine.root().join(dir)).into_iter().flatten().flatten()
            .filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.ends_with(".html"))
            .map(|n| if dir.is_empty() { n } else { format!("{dir}/{n}") }).collect();
        out.sort_unstable();
        out
    }

    /// Would git leave such a file out?
    pub fn ignored(&self, path: &str) -> bool {
        sci_engine::files::git(self.engine.root(), &["check-ignore", "-q", "--", path]).is_some()
    }

    /// Can it be written back without losing a byte that is not UTF-8?
    pub fn whole(&self, path: &str) -> bool {
        std::fs::read(self.engine.root().join(path)).is_ok_and(|b| std::str::from_utf8(&b).is_ok())
    }

    /// Is there such a file next to the sources, read or not?
    pub fn exists(&self, path: &str) -> bool {
        self.engine.root().join(path).exists()
    }

    /// The nearest directory above `path` that holds one of these files.
    /// Would this code mean the same in the file `to`? What is beside it, and its
    /// own name, are not.
    pub fn stands(&self, lang: Lang, code: &str, from: &str, to: &str) -> Result<(), String> {
        if from != to && matches!(lang, Lang::Rust | Lang::Kotlin | Lang::Swift) {
            let (a, b) = (self.text(from), self.text(to));
            let files: Vec<&Text> = [&a, &b].into_iter().filter_map(|t| (**t).as_ref()).collect();
            if let Some(name) = crate::own::given(lang, code, &files) {
                return Err(format!("`{name}` is not the same in both files"));
            }
        }
        let Some(tie) = sci_uast::tied(lang, code) else { return Ok(()) };
        let manifests: &[&str] = match lang {
            Lang::JavaScript | Lang::TypeScript => &["package.json"],
            Lang::Rust => &["Cargo.toml"],
            Lang::CSharp => &["*.csproj"],
            _ => &[],
        };
        let package = manifests.is_empty().then_some(false).unwrap_or_else(|| self.package(from, manifests) == self.package(to, manifests));
        if tie.holds(from, to, package) { Ok(()) } else { Err(format!("`{}` is not the same in both files", tie.word)) }
    }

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

    /// The macros that a file of C defines, by name: what each is replaced by.
    pub fn macros(&self, path: &str) -> Rc<HashMap<String, Vec<String>>> {
        if let Some(known) = self.macros.borrow().get(path) {
            return known.clone();
        }
        let mut out = HashMap::<String, Vec<String>>::new();
        if let Some(text) = self.text(path).as_ref() {
            for (at, define) in text.source.match_indices("define ") {
                let rest = &text.source[at + define.len()..];
                let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
                if end > 0 {
                    let lines = rest[end..].split_inclusive('\n').scan(true, |on, l| on.then(|| { *on = l.trim_end().ends_with('\\'); l }));
                    out.entry(rest[..end].to_owned()).or_default().push(lines.collect());
                }
            }
        }
        let out = Rc::new(out);
        self.macros.borrow_mut().insert(path.to_owned(), out.clone());
        out
    }

    /// What each function, value and class at the top of a file is about.
    pub fn senses(&self, text: &Text) -> Rc<Vec<(NodeId, Sense)>> {
        if let Some(known) = self.senses.borrow().get(&text.path) {
            return known.clone();
        }
        let tree = &text.tree;
        let all = tree.children(0).filter(|c| matches!(tree.node(*c).kind, Kind::Function | Kind::Let | Kind::Class));
        let out = Rc::new(all.map(|c| (c, Sense::of_function(&Parts { code: crate::view::slice(text, c), path: &text.path, name: tree.name(c), ..Default::default() }))).collect::<Vec<_>>());
        self.senses.borrow_mut().insert(text.path.clone(), out.clone());
        out
    }

    /// Who else calls this function of the file, for sure or perhaps: what `callers` says.
    pub fn callers(&self, lang: Lang, path: &str, name: &str) -> Vec<String> {
        let lang = lang.family();
        let known = self.calls.borrow().iter().find(|c| c.0 == lang).map(|c| c.1.clone());
        let calls = known.unwrap_or_else(|| {
            let new = Rc::new(self.engine.calls_in(&self.state, lang));
            self.calls.borrow_mut().push((lang, new.clone()));
            new
        });
        let sure = calls.of(name, Some(path)).into_iter().filter(|c| c.path == path && c.name == name).flat_map(|c| c.callers).map(|c| c.path);
        sure.chain(calls.loose(self.engine.root(), name).into_iter().map(|c| c.path)).filter(|p| p != path).collect()
    }

    pub fn unit(&self, path: &str) -> Option<&Unit> {
        self.at.get(path).map(|i| &self.units[*i])
    }

    /// The only class of this name.
    pub fn class(&self, name: &str) -> Option<(&Unit, &ClassDecl)> {
        let [(i, j)] = self.classes.get(name)?[..] else { return None };
        Some((&self.units[i], &self.units[i].classes[j]))
    }

    pub fn classes(&self, name: &str) -> impl Iterator<Item = (&Unit, &ClassDecl)> {
        self.classes.get(name).into_iter().flatten().map(|(i, j)| (&self.units[*i], &self.units[*i].classes[*j]))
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

    /// Is this type only declared in another one, that must be written before it?
    pub fn nested(&self, class: &str) -> bool {
        let all = self.classes.get(class).into_iter().flatten().map(|(i, j)| &self.units[*i].classes[*j]);
        // `extension A.B`: more of it, not where it is declared.
        let mut all = all.filter(|c| c.op != sci_uast::Op::Impl).peekable();
        all.peek().is_some() && all.all(|c| c.outer.is_some())
    }

    /// Is `class` declared with a type argument that must be written, impls included?
    pub fn generic_type(&self, class: &str) -> bool {
        // A lifetime may be left out, and what has a default.
        fn needed(p: &str) -> bool {
            let p = p.trim();
            !p.is_empty() && !p.starts_with('\'') && !p.contains('=')
        }
        self.classes.get(class).into_iter().flatten().any(|(i, j)| self.units[*i].classes[*j].vars.iter().any(|v| needed(v)))
            || ["struct ", "enum ", "type ", "trait "].iter().any(|k| {
                let pat = format!("{k}{class}<");
                self.holding(class).any(|p| {
                    self.beside(p).is_some_and(|s| {
                        s.match_indices(&pat).any(|(at, _)| {
                            let rest = &s[at + pat.len()..];
                            let params = &rest[..rest.find('>').unwrap_or(rest.len())];
                            params.split(',').any(needed)
                        })
                    })
                })
            })
    }

    /// Is a class of this name declared with types to give, `Heap<Element>`?
    /// `None` when the project has none, only extensions.
    pub fn generic(&self, class: &str) -> Option<bool> {
        let all = self.classes.get(class).into_iter().flatten().map(|(i, j)| &self.units[*i].classes[*j]);
        all.filter(|c| c.op != sci_uast::Op::Impl).map(|c| c.op != sci_uast::Op::Interface && !c.vars.is_empty()).reduce(|a, b| a || b)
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
        if let Some(known) = self.aliased.borrow().get(inside) {
            return known.map(|u| &*self.units[u].path);
        }
        let mut found = self.at.iter().filter(|(p, _)| {
            let stem = p.rsplit_once('.').map_or(p.as_str(), |(s, _)| s);
            let stem = stem.strip_suffix("/index").unwrap_or(stem);
            stem.strip_suffix(inside).is_some_and(|before| before.is_empty() || before.ends_with('/'))
        });
        let one = found.next().filter(|_| found.next().is_none()).map(|(_, u)| *u);
        self.aliased.borrow_mut().insert(inside.to_owned(), one);
        one.map(|u| &*self.units[u].path)
    }

    /// Files imported by the top level of `path`.
    fn imports(&self, path: &str) -> Rc<Vec<String>> {
        if let Some(known) = self.imported.borrow().get(path) {
            return known.clone();
        }
        let out = Rc::new(self.read_imports(path).into_iter().map(str::to_owned).collect::<Vec<_>>());
        self.imported.borrow_mut().insert(path.to_owned(), out.clone());
        out
    }

    fn read_imports(&self, path: &str) -> Vec<&str> {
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

    /// By which names the files of the project import this one.
    pub fn imported_as(&self, path: &str) -> Vec<&str> {
        let mut out = Vec::new();
        for unit in &self.units {
            let written = unit.exports.iter().filter_map(|(_, e)| if let Ex::Import(m, _) = e { Some(&**m) } else { None });
            out.extend(written.filter(|m| self.file_of(&unit.path, m) == Some(path)));
        }
        out.sort_unstable();
        out.dedup();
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
                stack.extend(self.imports(&path).iter().cloned());
            }
        }
        false
    }

    /// What the top of a file imports: files of the project, and packages.
    fn direct(&self, path: &str) -> Rc<Vec<String>> {
        if let Some(known) = self.direct.borrow().get(path) {
            return known.clone();
        }
        let modules = self.unit(path).into_iter().flat_map(|u| &u.exports).filter_map(|(_, ex)| if let Ex::Import(module, _) = ex { Some(&**module) } else { None });
        let own = |module: &&str| !module.starts_with("node:") && !crate::heads::standard(module);
        let out: HashSet<&str> = modules.filter_map(|m| self.file_of(path, m).or_else(|| Some(m).filter(own))).collect();
        let out = Rc::new(out.into_iter().map(str::to_owned).collect::<Vec<_>>());
        self.direct.borrow_mut().insert(path.to_owned(), out.clone());
        out
    }

    /// Everything that loading a file loads. Asked of the same files for each
    /// place a correction may go.
    fn loaded(&self, path: &str) -> Rc<HashSet<String>> {
        if let Some(known) = self.loaded.borrow().get(path) {
            return known.clone();
        }
        let mut out = HashSet::from([path.to_owned()]);
        let mut stack = vec![path.to_owned()];
        while let Some(at) = stack.pop() {
            for module in &*self.direct(&at) {
                if out.insert(module.clone()) {
                    stack.push(module.clone());
                }
            }
        }
        let out = Rc::new(out);
        self.loaded.borrow_mut().insert(path.to_owned(), out.clone());
        out
    }

    /// What `user` would load more, if it took something from `home`.
    pub fn burden(&self, home: &str, user: &str) -> usize {
        let (new, old) = (self.loaded(home), self.loaded(user));
        new.iter().filter(|p| *p != home && !old.contains(*p)).count()
    }

    pub fn links(&self) -> &Links {
        self.links.get_or_init(|| Links::of(self))
    }

    /// The same as [`Self::reaches`], by the names each file takes: no file is read.
    pub fn loads(&self, from: &str, to: &str) -> bool {
        let mut seen = HashSet::new();
        let mut stack = vec![from];
        while let Some(path) = stack.pop() {
            if path == to {
                return true;
            }
            if seen.insert(path) {
                stack.extend(self.links().from(path));
            }
        }
        false
    }

    /// Functions of the top of a file that at least two files use: its file,
    /// its name, who uses it, its code. For the measure of [`crate::place`].
    pub fn shared(&self) -> Vec<(String, String, Vec<String>, String)> {
        let mut out = Vec::new();
        for unit in &self.units {
            for f in unit.functions.iter().filter(|f| matches!(f.owner, Owner::None) && f.outer.is_none() && !f.name.is_empty()) {
                let mut users: Vec<String> = self.links().users(&unit.path, &f.name).into_iter().filter(|u| !sci_dup::is_test(u)).map(str::to_owned).collect();
                let text = self.text(&unit.path);
                let Some(text) = text.as_ref() else { continue };
                let n = text.tree.node(f.node);
                let code = text.source.get(n.start as usize..n.end as usize).unwrap_or_default();
                // It is one of them when it uses it itself: declaring or exporting it is no use.
                let span = (n.start, n.end);
                let given = |s: &str| ["export {", "export default ", "module.exports", "exports."].iter().any(|g| s.starts_with(g));
                let used = text.tree.children(0).filter(|c| {
                    let n = text.tree.node(*c);
                    n.start > span.0 || n.end < span.1
                });
                if used.map(|c| crate::view::slice(text, c)).any(|s| !given(s) && words(s).any(|w| w == &*f.name)) {
                    users.push(unit.path.to_string());
                }
                users.sort();
                if users.len() > 1 && !sci_dup::is_test(&unit.path) {
                    out.push((unit.path.to_string(), f.name.to_string(), users, code.to_owned()));
                }
            }
        }
        out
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
            // A type of the file, that the unit does not tell.
            if (*self.text(path)).as_ref().is_some_and(|t| matches!(t.tree.lang, Lang::Rust | Lang::C | Lang::Cpp) && t.tree.tops().into_iter().any(|id| t.tree.node(id).kind == Kind::Class && t.tree.name(id) == name)) {
                return Meaning::Of(path.into(), name.into());
            }
            // Types the language itself says are the same in every file.
            let builtin = matches!((unit.lang, name),
                (Lang::Kotlin, "Int" | "String" | "Long" | "Boolean" | "Double" | "Unit" | "List" | "Map")
                | (Lang::Swift, "Int" | "String" | "Bool" | "Double" | "Data" | "Date" | "URL"));
            if builtin && self.class(name).is_none() {
                return Meaning::Outside;
            }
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

/// A file of the interface: a page, or the code a designer wrote beside it.
fn page_file(rel: &str) -> bool {
    let low = rel.to_lowercase();
    let base = low.rsplit('/').next().unwrap_or("");
    [".xaml", ".axaml", ".razor", ".cshtml", ".g.cs"].iter().any(|e| low.ends_with(e)) || base.contains("designer") && base.ends_with(".cs")
}

/// The Java level in a build file: `17`, `VERSION_17`, `1.8` is 8.
fn version_of(rest: &str) -> Option<u32> {
    let start = rest.find(|c: char| c.is_ascii_digit())?;
    if start > 32 {
        return None;
    }
    let tok: String = rest[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut parts = tok.split('.').filter_map(|p| p.parse::<u32>().ok());
    let first = parts.next()?;
    match (first, parts.next()) {
        (1, Some(second)) => Some(second),
        (n, _) => Some(n),
    }
}

fn java_in(source: &str) -> Option<u32> {
    for key in ["maven.compiler.release", "maven.compiler.source", "maven.compiler.target", "sourceCompatibility", "JavaLanguageVersion.of(", "<java.version>"] {
        if let Some(at) = source.find(key) {
            if let Some(n) = version_of(&source[at + key.len()..]) {
                return Some(n);
            }
        }
    }
    for key in ["<release>", "release =", "release.set(", "release("] {
        if let Some(at) = source.find(key) {
            let rest = &source[at + key.len()..];
            let after = rest.trim_start();
            if key == "release =" && !(after.chars().next().is_some_and(|c| c.is_ascii_digit()) || after.starts_with("JavaVersion")) {
                continue;
            }
            if let Some(n) = version_of(rest) {
                return Some(n);
            }
        }
    }
    None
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
