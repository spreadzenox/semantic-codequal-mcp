//! What is reached from what runs, and what is left.
use crate::read::{binds, Decl, Facts, How, Reach, Use, NONE};
use crate::{frames, jvm, packages, read, text};
use sci_uast::Lang;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, RwLock};

pub type Id = usize;
/// A word that no declaration and no file has is `NONE`.
type Word = u32;

/// Why the public names of a library are kept.
pub const OFFERED: &str = "offered to other projects";

/// Words found in the files that are not read as code.
#[derive(Default)]
pub struct Outside {
    /// A page, a script, a setting names it.
    pub used: HashMap<String, (String, u32)>,
    /// Only a text for people does.
    pub told: HashMap<String, (String, u32)>,
    /// An example of a README or a test in a comment does.
    pub shown: HashMap<String, (String, u32)>,
    /// Names of the Go modules of the project.
    pub modules: Vec<String>,
    /// Names that installed headers of C declare.
    pub installed: HashSet<String>,
    /// Files that a published package gives whole.
    pub shipped: crate::shipped::Shipped,
    /// What sends messages to classes, by the names of their methods.
    pub engines: crate::engines::Engines,
}

impl Outside {
    /// A page writes `$store` as `store`.
    pub fn uses(&self, name: &str) -> bool {
        self.used.contains_key(name.trim_start_matches('$'))
    }
}

pub struct Graph<'a> {
    pub files: &'a [Facts],
    /// `(file, declaration)` of each identifier.
    pub decls: Vec<(usize, u32)>,
    first: Vec<Id>,
    /// The names of declarations and files, by their number.
    words: HashMap<&'a str, Word>,
    /// The word of each use of each file.
    spoken: Vec<Vec<Word>>,
    /// The declarations of each word, in the order of the files.
    by_name: Vec<Vec<Id>>,
    /// Those of them that any file may name, and those that only a folder may: it is the first file found there.
    wide: Vec<Vec<Id>>,
    beside: HashMap<(usize, Word), Vec<Id>>,
    folder: Vec<usize>,
    /// The classes that have this base and others.
    mixes: HashMap<&'a str, Vec<Id>>,
    /// The files that others call by each word.
    by_key: Vec<Vec<usize>>,
    by_folder: HashMap<&'a str, Vec<usize>>,
    /// The class of a method written outside of it, or the parent in its file.
    above: Vec<Option<Id>>,
    pub roots: Vec<Option<String>>,
    pub outside: &'a Outside,
    spaces: HashSet<&'a str>,
    /// The bases that extensions of Swift give to a type.
    adds: HashMap<&'a str, Vec<&'a String>>,
    /// By a written holder, then by name: the declarations of that name it holds.
    holders: RwLock<HashMap<String, HashMap<String, Arc<[Id]>>>>,
}

/// A declaration, or what a file does when it is loaded.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum From {
    Decl(Id),
    File(usize),
}

pub struct Alive {
    pub decls: Vec<bool>,
    pub files: Vec<bool>,
    /// What first reached each of them, where it is not a root.
    by: HashMap<From, From>,
}

impl Alive {
    /// The way from what runs to this declaration.
    pub fn way(&self, id: Id) -> Vec<From> {
        let mut out = vec![From::Decl(id)];
        while let Some(from) = self.by.get(&out[out.len() - 1]).filter(|f| !out.contains(f)) {
            out.push(*from);
        }
        out
    }
}

/// What other files call this one.
pub fn keys(path: &str) -> Vec<&str> {
    let stem = text::stem(path);
    let mut out = vec![stem];
    if matches!(stem, "index" | "__init__" | "mod") {
        let parent = text::folder(path).rsplit('/').next().unwrap_or("");
        out.push(parent);
        out.push("index");
    }
    out.sort();
    out.dedup();
    out
}

impl<'a> Graph<'a> {
    pub fn new(files: &'a [Facts], outside: &'a Outside, libraries: &[packages::Library]) -> Self {
        let mut graph = Self {
            files,
            decls: Vec::new(),
            first: Vec::new(),
            words: HashMap::new(),
            spoken: Vec::new(),
            by_name: Vec::new(),
            wide: Vec::new(),
            beside: HashMap::new(),
            folder: Vec::new(),
            mixes: HashMap::new(),
            by_key: Vec::new(),
            by_folder: HashMap::new(),
            above: Vec::new(),
            roots: Vec::new(),
            outside,
            adds: HashMap::new(),
            holders: RwLock::default(),
            spaces: files.iter().flat_map(|f| &f.spaces).map(String::as_str).collect(),
        };
        for (class, base) in files.iter().flat_map(|f| &f.adds) {
            graph.adds.entry(class).or_default().push(base);
        }
        let mut folders: HashMap<&str, usize> = HashMap::new();
        for (f, facts) in files.iter().enumerate() {
            let folder = *folders.entry(text::folder(&facts.path)).or_insert(f);
            graph.folder.push(folder);
            graph.first.push(graph.decls.len());
            for (d, decl) in facts.decls.iter().enumerate() {
                let id = graph.decls.len();
                graph.decls.push((f, d as u32));
                for name in std::iter::once(&decl.name).chain(&decl.also) {
                    let word = graph.word(name);
                    graph.by_name[word as usize].push(id);
                    match decl.reach {
                        Reach::Project => graph.wide[word as usize].push(id),
                        Reach::Folder => graph.beside.entry((folder, word)).or_default().push(id),
                        Reach::File | Reach::Around => {}
                    }
                }
                for base in decl.bases.iter().filter(|_| decl.bases.len() > 1) {
                    graph.mixes.entry(base).or_default().push(id);
                }
            }
            for key in keys(&facts.path) {
                let word = graph.word(key);
                graph.by_key[word as usize].push(f);
            }
            for part in text::folder(&facts.path).split('/') {
                graph.by_folder.entry(part).or_default().push(f);
            }
        }
        for facts in files {
            // They stand in the order of their words.
            let mut last = ("", NONE);
            graph.spoken.push(facts.uses.iter().map(|used| {
                if used.word != last.0 {
                    last = (&used.word, graph.words.get(used.word.as_str()).copied().unwrap_or(NONE));
                }
                last.1
            }).collect());
        }
        graph.above = (0..graph.decls.len()).map(|id| graph.find_above(id)).collect();
        graph.roots = graph.find_roots(libraries);
        graph
    }

    fn word(&mut self, name: &'a str) -> Word {
        let next = self.words.len() as Word;
        let word = *self.words.entry(name).or_insert(next);
        if word == next {
            self.by_name.push(Vec::new());
            self.wide.push(Vec::new());
            self.by_key.push(Vec::new());
        }
        word
    }

    fn all_named(&self, name: &str) -> &[Id] {
        self.words.get(name).map_or(&[], |word| &self.by_name[*word as usize])
    }

    /// The files that others call this way.
    fn called(&self, name: &str) -> &[usize] {
        self.words.get(name).map_or(&[], |word| &self.by_key[*word as usize])
    }

    pub fn decl(&self, id: Id) -> &'a Decl {
        let (f, d) = self.decls[id];
        &self.files[f].decls[d as usize]
    }

    pub fn file(&self, id: Id) -> &'a Facts {
        &self.files[self.decls[id].0]
    }

    /// Declarations of a file.
    pub fn held(&self, file: usize) -> std::ops::Range<Id> {
        self.first[file]..self.first[file] + self.files[file].decls.len()
    }

    /// Another class takes this one with a base from outside: `class Mail(Shared, SMTP)`.
    pub fn mixed_with(&self, class: Id) -> Option<&'a str> {
        let name = self.decl(class).name.as_str();
        let lang = self.lang(class);
        self.mixes.get(name).into_iter().flatten().map(|d| self.decl(*d)).find_map(|d| d.bases.iter().find(|b| *b != name && !frames::plain_for(lang, b) && !self.named(b).any(|o| self.lang(o) == lang && !std::ptr::eq(self.decl(o), d)))).map(String::as_str)
    }

    /// Declarations of this name.
    pub fn named(&self, name: &str) -> impl Iterator<Item = Id> + '_ {
        self.all_named(name).iter().copied()
    }

    pub fn above(&self, id: Id) -> Option<Id> {
        self.above[id]
    }

    fn lang(&self, id: Id) -> Lang {
        self.file(id).lang.map_or(Lang::C, Lang::family)
    }

    fn find_above(&self, id: Id) -> Option<Id> {
        let decl = self.decl(id);
        if decl.parent != NONE {
            return Some(self.first[self.decls[id].0] + decl.parent as usize);
        }
        // `impl From<A> for Role`: this `Role` may be that of another crate.
        if self.lang(id) == Lang::Rust && decl.root.is_some() {
            return None;
        }
        let owner = decl.path.strip_suffix(decl.name.as_str())?.trim_end_matches('.').rsplit('.').next()?;
        let folder = text::folder(&self.file(id).path);
        let same = |o: &&Id| {
            let other = self.decl(**o);
            matches!(other.kind, "class" | "type") && !other.member && self.lang(**o) == self.lang(id)
        };
        let found: Vec<&Id> = self.all_named(owner).iter().filter(same).collect();
        found.iter().find(|o| text::folder(&self.file(***o).path) == folder).or(found.first()).map(|o| **o)
    }

    /// `Outer::Inner::printError`: every word before the name is a namespace declared in the project.
    pub fn namespace_owner(&self, id: Id) -> bool {
        let decl = self.decl(id);
        let Some(owner) = decl.path.strip_suffix(decl.name.as_str()) else { return false };
        let owner = owner.trim_end_matches('.');
        !owner.is_empty() && owner.split('.').all(|w| self.spaces.contains(w))
    }

    /// May this module be one of the project?
    fn ours(&self, module: &str) -> bool {
        // `::Nokogiri`, before the name of a base.
        if let Some(first) = module.strip_prefix("::") {
            return first.is_empty() || self.spaces.contains(first) || !self.all_named(first).is_empty() || self.by_folder.contains_key(first);
        }
        let first = module.split(['.', '/', ':', '\\']).next().unwrap_or("");
        let scoped = module.strip_prefix('@').and_then(|m| m.split('/').nth(1));
        let first = scoped.unwrap_or(first);
        module.is_empty() || first.is_empty() || self.outside.modules.iter().any(|m| within(module, &m.replace('/', "."))) || module.starts_with(['.', '~', '#', '/']) || module.starts_with("@/") || self.by_folder.contains_key(first) || !self.called(first).is_empty()
    }

    /// Can no base call this method, because it would say so?
    pub fn closed(&self, id: Id) -> bool {
        let decl = self.decl(id);
        match self.file(id).lang {
            Some(Lang::Kotlin) => true,
            Some(Lang::Java) => !decl.public || decl.reach == Reach::File || self.file(id).overrides,
            Some(Lang::Swift | Lang::CSharp | Lang::Php) => !decl.public,
            _ => false,
        }
    }

    /// The first base of a class that the project does not hold and that is not a plain one.
    pub fn foreign(&self, class: Id) -> Option<String> {
        let mut names = Vec::new();
        self.foreign_bases(class, &mut HashSet::new(), &mut names);
        names.into_iter().find(|b| !frames::plain_for(self.lang(class), b))
    }

    /// `struct Rows: Layout` that has `explicitAlignment`: SwiftUI calls it when it is there.
    fn answers_usual(&self, class: Id, name: &str) -> bool {
        let mut bases = Vec::new();
        self.foreign_bases(class, &mut HashSet::new(), &mut bases);
        bases.iter().any(|b| frames::asked_by(b, name))
    }

    /// Those written after its name, and those that extensions of Swift give it.
    fn bases(&self, id: Id) -> impl Iterator<Item = &'a String> + '_ {
        let added = self.adds.get(self.decl(id).name.as_str()).filter(|_| self.lang(id) == Lang::Swift);
        self.decl(id).bases.iter().chain(added.into_iter().flatten().copied())
    }

    /// `partial class One : IOutside` in one file, its methods in another.
    fn parts(&self, id: Id) -> Vec<Id> {
        let decl = self.decl(id);
        if self.lang(id) != Lang::CSharp || decl.kind != "class" {
            return Vec::new();
        }
        self.named(&decl.name).filter(|o| *o != id && self.lang(*o) == Lang::CSharp && self.decl(*o).kind == "class" && self.decl(*o).path == decl.path).collect()
    }

    /// Classes taken together with a base from outside, which may then call
    /// them: `class Two : Impl, IDeep { }`.
    fn mixes(&self) -> HashMap<(Lang, &'a str), String> {
        let mut out = HashMap::new();
        for id in (0..self.decls.len()).filter(|id| self.decl(*id).kind == "class") {
            let bases: Vec<&String> = self.parts(id).into_iter().chain([id]).flat_map(|p| self.bases(p).collect::<Vec<_>>()).collect();
            if bases.len() < 2 {
                continue;
            }
            let lang = self.lang(id);
            let ours = |b: &str| self.named(b).any(|o| o != id && self.lang(o) == lang && matches!(self.decl(o).kind, "class" | "type"));
            if let Some(other) = bases.iter().find(|b| !ours(b) && !frames::plain_for(lang, b)) {
                for base in bases.iter().filter(|b| ours(b)) {
                    out.entry((lang, base.as_str())).or_insert_with(|| (*other).clone());
                }
            }
        }
        out
    }

    /// The bases of a class that the project does not declare, followed upwards.
    fn foreign_bases(&self, id: Id, seen: &mut HashSet<Id>, out: &mut Vec<String>) {
        if !seen.insert(id) {
            return;
        }
        for part in self.parts(id) {
            self.foreign_bases(part, seen, out);
        }
        for (i, base) in self.bases(id).enumerate() {
            // `try: from lib import Base`, and a class `Base` when it is missing.
            if let Some(module) = self.decl(id).from.get(i).filter(|m| !self.ours(m)) {
                // The `Protocol` of `typing` calls nothing, that of a library may.
                out.push(if frames::at_home(base, module) { base.clone() } else { format!("{module}.{base}") });
                continue;
            }
            // The `MonoBehaviour` of `tests/stubs` stands for the real one.
            let stands = |b: Id| self.file(b).test && !self.file(id).test;
            let known: Vec<Id> = self.named(base).filter(|b| *b != id && matches!(self.decl(*b).kind, "class" | "type") && self.lang(*b) == self.lang(id) && !stands(*b)).collect();
            if known.is_empty() {
                out.push(base.clone());
            }
            for base in known {
                self.foreign_bases(base, seen, out);
            }
        }
    }

    fn find_roots(&self, libraries: &[packages::Library]) -> Vec<Option<String>> {
        let mut promised: HashSet<(Lang, &str)> = HashSet::new();
        let mut looked: HashSet<(Lang, &str)> = HashSet::new();
        let mut pieces: HashSet<(Lang, &str, bool)> = HashSet::new();
        let scanned: HashSet<Lang> = self.files.iter().filter(|f| f.scans && !f.test).filter_map(|f| f.lang).collect();
        // A type that answers an interface of another package has other methods for it.
        let elsewhere = |module: &String| !frames::go_standard(module) && !self.outside.modules.iter().any(|m| within(module, &m.replace('/', ".")));
        for facts in self.files {
            let lang = facts.lang.map_or(Lang::C, Lang::family);
            for decl in &facts.decls {
                if decl.promise && decl.member {
                    promised.insert((lang, &decl.name));
                }
            }
            for (piece, end) in &facts.made {
                match piece.strip_suffix('.') {
                    Some(class) => looked.insert((lang, class)),
                    None => pieces.insert((lang, piece, *end)),
                };
            }
        }
        let mut pieces: Vec<_> = pieces.into_iter().collect();
        let handed: HashMap<(Lang, &str), &str> = self.files.iter().filter(|f| !f.test).flat_map(|f| f.handed.iter().map(move |(c, m)| (f, c, m))).filter(|(_, _, m)| match m.strip_prefix('?') { Some(method) => self.all_named(method).is_empty(), None => !self.ours(m) }).map(|(f, c, m)| ((f.lang.map_or(Lang::C, Lang::family), c.as_str()), m.as_str())).collect();
        pieces.sort();
        let loads = self.files.iter().any(|f| f.scans && matches!(f.lang, Some(Lang::C | Lang::Cpp)));
        let answers: HashSet<Id> = (0..self.decls.len()).filter(|id| self.decl(*id).asks.iter().any(elsewhere)).filter_map(|id| self.above[id]).collect();
        let beans = self.files.iter().any(|f| matches!(f.lang, Some(Lang::Java | Lang::Kotlin)) && !f.test && f.modules.iter().any(|m| jvm::reads_beans(m)));
        let mut out = Vec::with_capacity(self.decls.len());
        let mut bases: HashMap<Id, Option<String>> = HashMap::new();
        let mixes = self.mixes();
        let based: HashSet<(Lang, &str)> = (0..self.decls.len()).flat_map(|id| self.bases(id).map(move |b| (self.lang(id), b.as_str()))).collect();
        // Files another file loads as a module: their names are judged as before.
        let mut loaded: HashSet<usize> = HashSet::new();
        for (g, facts) in self.files.iter().enumerate() {
            for used in facts.uses.iter().filter(|u| matches!(u.how, How::Module | How::Default | How::All)) {
                for f in self.targets(g, used).1 {
                    if f != g {
                        loaded.insert(f);
                    }
                }
            }
        }
        let replaced: HashSet<(Lang, &str)> = (0..self.decls.len()).filter(|id| self.decl(*id).member && self.decl(*id).root.as_deref() == Some("written `override`")).map(|id| (self.lang(id), self.decl(id).name.as_str())).collect();
        for id in 0..self.decls.len() {
            let (decl, facts) = (self.decl(id), self.file(id));
            let lang = self.lang(id);
            let mut root = decl.root.clone();
            if root.is_none() && decl.reach != Reach::Around && (decl.public || !binds(lang)) {
                root = facts.place().map(str::to_owned);
            }
            if root.is_none() && decl.parent == NONE && !loaded.contains(&self.decls[id].0) && frames::executed(facts) {
                root = Some("read by its tool".into());
            }
            let foreign = |class: Id, bases: &mut HashMap<Id, Option<String>>| {
                bases.entry(class).or_insert_with(|| self.foreign(class)).clone()
            };
            // A class its file keeps cannot be looked for from outside.
            if root.is_none() && decl.kind == "class" && decl.reach != Reach::File {
                root = foreign(id, &mut bases).map(|b| format!("extends {b}, which may look for it"));
            }
            if root.is_none() && decl.kind == "class" && scanned.contains(&lang) && self.kin(&decl.bases, lang) {
                root = Some("found among the classes of its base".into());
            }
            if root.is_none() && decl.member {
                if let Some(class) = self.above[id].filter(|c| matches!(self.decl(*c).kind, "class" | "type")) {
                    let hidden = decl.reach == Reach::File || decl.name.starts_with('_') || !decl.public;
                    if decl.kind == "function" {
                        if let Some(who) = self.outside.engines.sends(lang, &decl.name).filter(|_| root.is_none() && foreign(class, &mut bases).is_some()) {
                            root = Some(format!("a message that {who} sends by its name"));
                        }
                        if root.is_none() && crate::engines::observes(lang, &self.decl(class).name, &decl.name) {
                            root = Some("called by its framework, by the name of what happens".into());
                        }
                        if root.is_none() && !hidden && lang == Lang::Swift && self.answers_usual(class, &decl.name) {
                            root = Some("asked for by a usual protocol".into());
                        }
                        let answers = matches!(lang, Lang::Go | Lang::Swift | Lang::Python | Lang::TypeScript) || self.parts(class).into_iter().chain([class]).any(|c| !self.decl(c).bases.is_empty()) && !(lang == Lang::Java && self.closed(id));
                        if promised.contains(&(lang, decl.name.as_str())) && !decl.promise && answers {
                            root = Some("asked for by an interface".into());
                        }
                        if let Some(base) = foreign(class, &mut bases).filter(|b| root.is_none() && !hidden && !(lang == Lang::Java && self.closed(id)) && !frames::known_base(lang, b, &decl.name, &facts.path)) {
                            root = Some(format!("may be called by {base}, its base"));
                        }
                    }
                    let owner = (lang, self.decl(class).name.as_str());
                    if let Some(base) = mixes.get(&owner).filter(|b| root.is_none() && !hidden && !frames::known_base(lang, b, &decl.name, &facts.path)) {
                        root = Some(format!("its class is taken together with {base}, which may ask for it"));
                    }
                    // Without it, nothing would be there to replace.
                    if root.is_none() && based.contains(&owner) && replaced.contains(&(lang, decl.name.as_str())) {
                        root = Some("replaced by a class under its own".into());
                    }
                    if decl.kind == "constant" && decl.public && root.is_none() {
                        root = foreign(class, &mut bases).map(|b| format!("may be read by {b}, its base"));
                    }
                    if root.is_none() && decl.public && answers.contains(&class) {
                        root = Some("speaks of types of another package, which may ask for it".into());
                    }
                    // An interface of theirs cannot speak of a type of ours.
                    if let Some(module) = handed.get(&(lang, self.decl(class).name.as_str())).filter(|_| root.is_none() && decl.kind == "function" && !hidden && !decl.asks.iter().any(|m| self.ours(m))) {
                        root = Some(format!("its class is handed to {}, which may call it", module.trim_start_matches('?')));
                    }
                    // A bean is written as JSON, or read by a page, through its getters.
                    let bean = beans && lang == Lang::Java && decl.kind == "function" && decl.public && !self.decl(class).root.as_deref().is_some_and(jvm::serves);
                    if root.is_none() && bean && (decl.accessor || jvm::getter(&decl.name) && decl.free || jvm::setter(&decl.name) && !decl.free) {
                        root = Some("a getter, which a page or a serializer may call".into());
                    }
                    if looked.contains(&(lang, self.decl(class).name.as_str())) {
                        root = Some("its class looks methods up by name".into());
                    }
                }
            }
            if root.is_none() && decl.default && text::folder(&facts.path).split('/').any(|d| matches!(d, "pages" | "routes" | "screens")) {
                root = Some("a page, opened by its place".into());
            }
            if root.is_none() && matches!(facts.lang, Some(Lang::C | Lang::Cpp)) {
                let owner = self.above[id].filter(|_| decl.member).map_or(decl.name.as_str(), |a| self.decl(a).name.as_str());
                if self.outside.installed.contains(owner) && decl.reach == Reach::Project {
                    root = Some(OFFERED.into());
                } else if loads && ["_init", "_deinit", "_exit", "_load", "_unload", "_register", "_abicheck", "_plugin", "_entry"].iter().any(|e| decl.name.ends_with(e)) {
                    root = Some("named as what a loader of modules asks for".into());
                }
            }
            if root.is_none() && packages::offered(libraries, &facts.path, decl, self.above[id].is_none_or(|a| self.decl(a).public)) {
                root = Some(OFFERED.into());
            }
            if root.is_none() && decl.reach != Reach::Around {
                let made = pieces.iter().find(|(l, piece, end)| (*l == lang || piece.len() > 4 && piece.contains('_')) && fits(&decl.name, piece, *end) || *l == lang && matches!(lang, Lang::C | Lang::Cpp) && if *end { decl.name.ends_with(*piece) } else { decl.name.starts_with(*piece) });
                root = made.map(|(_, piece, _)| format!("a name made with \"{piece}\" may be this one"));
            }
            // `<case>CodingKeys` of a Codable enumeration: the compiler reads it for that case.
            if root.is_none() && lang == Lang::Swift && matches!(decl.kind, "class" | "type") {
                if let Some(prefix) = decl.name.strip_suffix("CodingKeys").filter(|p| !p.is_empty()) {
                    if let Some(parent) = self.above[id].filter(|a| self.decl(*a).kind == "type") {
                        let codable = self.bases(parent).any(|b| matches!(b.as_str(), "Codable" | "Encodable" | "Decodable"));
                        let named = self.decl(parent).cases.iter().any(|c| {
                            let mut named = String::new();
                            let mut chars = c.chars();
                            if let Some(first) = chars.next() {
                                named.extend(first.to_uppercase());
                                named.push_str(chars.as_str());
                            }
                            named == prefix
                        });
                        if codable && named {
                            root = Some("read by the compiler for a case of its Codable enum".into());
                        }
                    }
                }
            }
            out.push(root);
        }
        // `class Setup { static void Main() … }`: the program starts there.
        for id in 0..out.len() {
            if let Some(class) = self.above[id].filter(|_| self.decl(id).name == "Main" || self.decl(id).name == "main" && matches!(self.lang(id), Lang::Java | Lang::Swift)) {
                out[class].get_or_insert_with(|| "holds the entry of the program".into());
            }
        }
        // A class whose methods something registers is itself found by it,
        // unless its file keeps it: nothing outside can register it.
        for id in 0..out.len() {
            if out[id].as_deref().is_some_and(|r| r.starts_with("marked")) {
                if let Some(class) = self.above[id].filter(|a| self.lang(id) != Lang::Python && self.decl(*a).reach != Reach::File) {
                    if out[class].is_none() {
                        out[class] = Some("holds a method that is registered".into());
                    }
                }
            }
        }
        out
    }

    /// Has it a base that the project declares, exceptions apart?
    fn kin(&self, bases: &[String], lang: Lang) -> bool {
        bases.iter().filter(|b| !frames::plain_for(lang, b)).any(|b| self.all_named(b).iter().any(|d| matches!(self.decl(*d).kind, "class" | "type") && self.lang(*d) == lang))
    }

    fn sees(&self, from: usize, to: Id) -> bool {
        let there = self.decls[to].0;
        match self.decl(to).reach {
            Reach::Around => false,
            Reach::File => from == there,
            Reach::Folder => self.folder[from] == self.folder[there],
            Reach::Project => true,
        }
    }

    /// A declaration of a language this one bridges to, when this language
    /// declares no name like it: Kotlin/Native, a bridging header.
    fn partner(&self, file: usize, id: Id) -> bool {
        let (Some(from), Some(to)) = (self.files[file].lang, self.files[self.decls[id].0].lang) else { return false };
        matches!(
            (from, to),
            (Lang::Swift, Lang::Kotlin)
                | (Lang::Kotlin, Lang::Swift)
                | (Lang::Java, Lang::Kotlin)
                | (Lang::Kotlin, Lang::Java)
                | (Lang::Swift, Lang::Cpp)
                | (Lang::Cpp, Lang::Swift)
                | (Lang::C, Lang::Cpp)
                | (Lang::C, Lang::Swift)
                | (Lang::C, Lang::Rust)
                | (Lang::C, Lang::Python)
        ) && !self.all_named(&self.decl(id).name).iter().any(|o| self.files[self.decls[*o].0].lang == Some(from))
    }

    /// A class kept inside another, where a program reaches it by its whole path.
    pub(crate) fn inner_class(&self, id: Id) -> bool {
        let class = |id: Id| self.decl(id).kind == "class";
        class(id) && self.above(id).is_some_and(class) && matches!(self.lang(id), Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::Swift)
    }

    /// Whether what stands before a member, `via`, may be the type that holds `id`:
    /// `Self`, a subclass, an alias or a value may. Only the written holder of another
    /// declaration of that name, and not of this one, is another type. By `self` a holder
    /// over or under this one may also hold it: the call may land on either.
    pub(crate) fn holder_ok(&self, id: Id, via: &str, mine: bool) -> bool {
        let segments: Vec<&str> = via.split(['.', ':']).filter(|s| !s.is_empty()).collect();
        let Some(first) = segments.iter().position(|s| s.chars().next().is_some_and(char::is_uppercase)) else { return true };
        let q = segments[first..].join(".");
        let holds = |path: &str| path.rsplit_once(['.', ':']).and_then(|(h, _)| h.trim_end_matches(':').strip_suffix(q.as_str())).is_some_and(|before| before.is_empty() || before.ends_with(['.', ':']));
        let decl = self.decl(id);
        if holds(&decl.path) {
            return true;
        }
        // An enumeration case: `RepairState.Pressing` is the case, not a method of that name on another class.
        let tail = segments.last().copied().unwrap_or("");
        let case_of = self.named(tail).filter(|d| self.lang(*d) == self.lang(id)).any(|d| self.decl(d).cases.iter().any(|c| c == &decl.name));
        if case_of {
            return false;
        }
        // This one is not held: no need to leave it out of those that are.
        let known = self.holders.read().ok().and_then(|all| all.get(&q)?.get(decl.name.as_str()).cloned());
        let others = known.unwrap_or_else(|| {
            let found: Arc<[Id]> = self.named(&decl.name).filter(|d| holds(&self.decl(*d).path)).collect();
            if let Ok(mut all) = self.holders.write() {
                all.entry(q.clone()).or_default().insert(decl.name.clone(), found.clone());
            }
            found
        });
        if others.is_empty() {
            if !mine {
                return true;
            }
            // By `self`: only a holder over or under the class around it, or that class itself, may hold it.
            let Some(holder) = self.holder_of(id) else { return true };
            let last = q.rsplit('.').next().unwrap_or("");
            let same = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && (a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}")));
            return self.named(last).filter(|c| matches!(self.decl(*c).kind, "class" | "type")).any(|c| {
                let path = self.decl(c).path.replace("::", ".");
                same(&path, &q) && (c == holder || self.is_base_of(holder, c) || self.is_base_of(c, holder))
            });
        }
        if !mine {
            return false;
        }
        // By `self` a holder under the class around it may hold it as well: the call may land on either.
        // The holder around it, when it declares the name itself, stands over those between it and this one.
        let Some(holder) = self.holder_of(id) else { return others.iter().all(|other| self.kin_holders(*other, id)) };
        let last = q.rsplit('.').next().unwrap_or("");
        let same = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && (a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}")));
        self.named(last).filter(|c| matches!(self.decl(*c).kind, "class" | "type")).any(|c| {
            let path = self.decl(c).path.replace("::", ".");
            if !same(&path, &q) {
                return false;
            }
            if others.iter().any(|o| self.holder_of(*o) == Some(c)) {
                self.is_base_of(c, holder)
            } else {
                c == holder || self.is_base_of(holder, c) || self.is_base_of(c, holder)
            }
        })
    }

    /// The class or type that holds a declaration, found by its parent or by the holder in its path.
    fn holder_of(&self, id: Id) -> Option<Id> {
        if let Some(above) = self.above[id].filter(|a| matches!(self.decl(*a).kind, "class" | "type")) {
            return Some(above);
        }
        let parent = self.decl(id).path.replace("::", ".");
        let (holder, _) = parent.rsplit_once('.')?;
        if holder.is_empty() {
            return None;
        }
        let same = |a: &str, b: &str| a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}"));
        self.named(holder.rsplit('.').next().unwrap_or(holder)).filter(|c| {
            if !matches!(self.decl(*c).kind, "class" | "type") {
                return false;
            }
            let path = self.decl(*c).path.replace("::", ".");
            same(&path, holder)
        }).min()
    }

    /// Whether `from` is a base of `to`, widening through the bases of the project.
    fn is_base_of(&self, from: Id, to: Id) -> bool {
        if from == to {
            return true;
        }
        let mut seen: HashSet<Id> = HashSet::new();
        let mut waiting = vec![to];
        while let Some(at) = waiting.pop() {
            if !seen.insert(at) {
                continue;
            }
            for base in self.bases(at) {
                for next in self.named(base).filter(|b| *b != at && matches!(self.decl(*b).kind, "class" | "type") && self.lang(*b) == self.lang(at)) {
                    if next == from {
                        return true;
                    }
                    waiting.push(next);
                }
            }
        }
        false
    }

    /// Whether the holders of two declarations of one name stand one over or under the other, or are one.
    fn kin_holders(&self, one: Id, other: Id) -> bool {
        match (self.holder_of(one), self.holder_of(other)) {
            (Some(a), Some(b)) => a == b || self.is_base_of(a, b) || self.is_base_of(b, a),
            _ => {
                let parent = |id: Id| {
                    let path = self.decl(id).path.replace("::", ".");
                    path.rsplit_once('.').map_or("", |(h, _)| h).to_owned()
                };
                let (a, b) = (parent(one), parent(other));
                !a.is_empty() && (a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}")))
            }
        }
    }

    /// Whether `via` writes the type that holds `id`, a class under it or one it is under.
    pub(crate) fn holds_type(&self, id: Id, parent: &str, via: &str) -> bool {
        let segments: Vec<&str> = via.split(['.', ':']).filter(|s| !s.is_empty()).collect();
        let Some(first) = segments.iter().position(|s| s.chars().next().is_some_and(char::is_uppercase)) else { return false };
        let q = segments[first..].join(".");
        let same = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && (a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}")));
        if same(parent, &q) {
            return true;
        }
        let Some(above) = self.holder_of(id) else { return false };
        let last = q.rsplit('.').next().unwrap_or("");
        self.named(last).filter(|c| matches!(self.decl(*c).kind, "class" | "type")).any(|c| {
            let path = self.decl(c).path.replace("::", ".");
            same(&path, &q) && (c == above || self.is_base_of(c, above) || self.is_base_of(above, c))
        })
    }

    /// Whether a name said in this file, this way, may stand for a declaration that has it.
    fn stands(&self, file: usize, how: How, via: &str, mine: bool, id: Id) -> bool {
        let facts = &self.files[file];
        let lang = facts.lang.map_or(Lang::C, Lang::family);
        let (decl, own) = (self.decl(id), self.decls[id].0 == file);
        match how {
            How::Here => own && decl.parent == NONE,
            // Swift calls the functions of C as they are.
            How::Bare => (self.lang(id) == lang || lang == Lang::Swift && self.lang(id) == Lang::C || self.partner(file, id)) && self.sees(file, id) && (!binds(lang) || !decl.member),
            How::Member => (self.lang(id) == lang || self.partner(file, id)) && self.sees(file, id) && (!binds(lang) || decl.member || !own) && self.holder_ok(id, via, mine),
            // `#[serde(default = "name")]`, `GetMethod("Name")`: a text may name code. A class
            // kept inside another answers to its whole path only, which the gate reads.
            How::Text => self.sees(file, id) && !self.inner_class(id),
            How::Again => facts.place().is_some() && self.lang(id) == lang && decl.parent == NONE && decl.public,
            _ => false,
        }
    }

    /// The declarations of a word that this file holds.
    fn own(&self, file: usize, word: Word) -> &[Id] {
        let (all, held) = (self.by_name.get(word as usize).map_or(&[][..], Vec::as_slice), self.held(file));
        let start = all.partition_point(|id| *id < held.start);
        &all[start..start + all[start..].partition_point(|id| *id < held.end)]
    }

    /// Those that only this file or its folder may name.
    fn near<'b>(&'b self, file: usize, how: How, word: Word, via: &'b str, mine: bool) -> impl Iterator<Item = Id> + 'b {
        let here = how == How::Here;
        let own = self.own(file, word).iter().filter(move |id| here || self.decl(**id).reach == Reach::File);
        let folder = self.beside.get(&(self.folder[file], word)).filter(|_| !here);
        own.chain(folder.into_iter().flatten()).copied().filter(move |id| self.stands(file, how, via, mine, *id))
    }

    /// Those that any file may name.
    fn far<'b>(&'b self, file: usize, how: How, word: Word, via: &'b str, mine: bool) -> impl Iterator<Item = Id> + 'b {
        let all = self.wide.get(word as usize).filter(|_| how != How::Here);
        all.into_iter().flatten().copied().filter(move |id| self.stands(file, how, via, mine, *id))
    }

    /// What a name may stand for, said in this file, this way.
    fn stood(&self, file: usize, used: &Use) -> Vec<Id> {
        let word = self.words.get(used.word.as_str()).copied().unwrap_or(NONE);
        let mut out: Vec<Id> = self.near(file, used.how, word, &used.via, used.mine).chain(self.far(file, used.how, word, &used.via, used.mine)).collect();
        out.sort_unstable();
        out
    }

    /// Declarations that a use may stand for, and files that it loads.
    pub fn targets(&self, file: usize, used: &Use) -> (Vec<Id>, Vec<usize>) {
        let facts = &self.files[file];
        let lang = facts.lang.map_or(Lang::C, Lang::family);
        let named = || self.named(&used.word);
        let loaded = |key: &str| -> Vec<usize> {
            self.called(key).iter().copied().filter(|f| self.files[*f].lang.map(Lang::family) == facts.lang.map(Lang::family)).collect()
        };
        let offered = |files: &[usize]| -> Vec<Id> {
            files.iter().flat_map(|f| self.held(*f)).filter(|d| self.decl(*d).parent == NONE && self.decl(*d).public).collect()
        };
        // `const cart = require('./cart')`, where the module is a class or a function.
        let whole = |files: &[usize]| -> Vec<Id> {
            files.iter().filter_map(|f| Some((*f, self.files[*f].whole.as_deref()?))).flat_map(|(f, name)| self.held(f).filter(move |d| self.decl(*d).parent == NONE && self.decl(*d).name == name)).collect()
        };
        match used.how {
            How::Own(d) => (vec![self.first[file] + d as usize], Vec::new()),
            How::Here | How::Bare | How::Member => (self.stood(file, used), Vec::new()),
            How::Text => (self.stood(file, used), self.called(&used.word).to_vec()),
            How::Path => {
                let end = format!("/{}", used.word);
                let files: Vec<usize> = self.called(text::stem(&used.word)).iter().copied().filter(|f| format!("/{}", self.files[*f].path).ends_with(&end)).collect();
                (offered(&files), files)
            }
            How::Module => {
                let files = loaded(&used.word);
                (whole(&files), files)
            }
            How::Default => {
                let files = loaded(&used.word);
                (offered(&files).into_iter().filter(|d| self.decl(*d).default).chain(whole(&files)).collect(), files)
            }
            How::All => {
                let files = loaded(&used.word);
                // `import * as all from './index.js'`, where the index offers what others hold.
                let (mut whole, mut at) = (files.clone(), 0);
                while at < whole.len() {
                    let more: Vec<usize> = self.files[whole[at]].stars.iter().flat_map(|key| loaded(key)).filter(|f| !whole.contains(f)).collect();
                    whole.extend(more);
                    at += 1;
                }
                let mut decls = offered(&whole);
                let again = whole.iter().flat_map(|f| self.files[*f].again.keys()).flat_map(|n| self.named(n));
                decls.extend(again.filter(|d| self.decl(*d).parent == NONE && self.decl(*d).public && self.lang(*d) == lang));
                decls.sort_unstable();
                decls.dedup();
                (decls, files)
            }
            How::Folder => {
                let last = used.word.rsplit('/').next().unwrap_or("");
                let own = text::folder(&facts.path);
                let within = |f: &usize| {
                    let folder = text::folder(&self.files[*f].path);
                    match used.word.strip_prefix('/') {
                        // Its own folder: what stands beside it, not all below.
                        Some(exact) if exact == own => folder == own,
                        Some(exact) => folder.strip_prefix(exact).is_some_and(|r| r.is_empty() || r.starts_with('/')),
                        None => format!("/{folder}/").contains(&format!("/{}/", used.word)),
                    }
                };
                let files: Vec<usize> = self.by_folder.get(last).into_iter().flatten().copied().filter(within).collect();
                (offered(&files), files)
            }
            // `export { default } from './Client'` in a page: its framework takes it.
            How::Again if facts.place().is_some() => {
                let files = loaded(&used.word);
                let taken = offered(&files).into_iter().filter(|d| self.decl(*d).default);
                (named().filter(|d| self.stands(file, used.how, "", false, *d)).chain(taken).collect(), Vec::new())
            }
            How::Again | How::Idle => (Vec::new(), Vec::new()),
        }
    }

    /// Everything reached from what runs; `tests` adds what the tests run.
    pub fn alive(&self, tests: bool) -> Alive {
        let count = self.decls.len();
        let mut out = Alive { decls: vec![false; count], files: vec![false; self.files.len()], by: HashMap::new() };
        let mut named = vec![false; count];
        let mut queue: VecDeque<From> = VecDeque::new();
        let mut below: Vec<Vec<Id>> = vec![Vec::new(); count];
        for id in 0..count {
            if let Some(above) = self.above[id] {
                below[above].push(id);
            }
        }
        // The uses of each file, by the declaration that holds them.
        let inside: Vec<Vec<u32>> = self.files.iter().map(|facts| {
            let mut order: Vec<u32> = (0..facts.uses.len() as u32).collect();
            order.sort_by_key(|at| facts.uses[*at as usize].from);
            order
        }).collect();
        let ready = |id: Id, named: &[bool], alive: &[bool]| {
            let decl = self.decl(id);
            !alive[id] && (tests || !decl.test) && (named[id] || self.roots[id].is_some() || decl.test && decl.reach != Reach::Around) && self.above[id].is_none_or(|a| alive[a])
        };
        for (f, facts) in self.files.iter().enumerate() {
            let lang = facts.lang.unwrap_or(Lang::C);
            let runs = !binds(lang) || !facts.quiet || facts.place().is_some() || keys(&facts.path).iter().any(|k| self.outside.used.contains_key(*k));
            if (tests || !facts.test) && (runs || facts.test) {
                out.files[f] = true;
                queue.push_back(From::File(f));
            }
        }
        for id in 0..count {
            let decl = self.decl(id);
            // No text can call what a module of JavaScript keeps for itself.
            let facts = &self.files[self.decls[id].0];
            let own = decl.reach == Reach::File && facts.modular && facts.lang.is_some_and(|l| matches!(l, Lang::JavaScript | Lang::TypeScript)) && [".ts", ".tsx", ".js", ".jsx", ".mjs", ".mts"].iter().any(|e| facts.path.ends_with(e));
            let outside = decl.reach != Reach::Around && !own && std::iter::once(&decl.name).chain(&decl.also).any(|n| self.outside.uses(n));
            let outside = outside || decl.reach != Reach::Around && decl.public && self.outside.shown.contains_key(&decl.name) && !decl.test;
            named[id] = outside;
        }
        for id in 0..count {
            if ready(id, &named, &out.decls) {
                out.decls[id] = true;
                queue.push_back(From::Decl(id));
            }
        }
        let mut once = Once::new(self);
        while let Some(from) = queue.pop_front() {
            let (file, holder) = match from {
                From::File(f) => (f, NONE),
                From::Decl(id) => {
                    for inner in &below[id] {
                        if ready(*inner, &named, &out.decls) {
                            out.decls[*inner] = true;
                            out.by.entry(From::Decl(*inner)).or_insert(from);
                            queue.push_back(From::Decl(*inner));
                        }
                    }
                    let (f, d) = self.decls[id];
                    if !out.files[f] {
                        out.files[f] = true;
                        out.by.insert(From::File(f), from);
                        queue.push_back(From::File(f));
                    }
                    (f, d)
                }
            };
            let facts = &self.files[file];
            let holder_of = |at: &u32| facts.uses[*at as usize].from;
            let mine = &inside[file][inside[file].partition_point(|at| holder_of(at) < holder)..];
            for (at, used) in mine[..mine.partition_point(|at| holder_of(at) == holder)].iter().map(|at| (*at as usize, &facts.uses[*at as usize])) {
                if used.test && !tests {
                    continue;
                }
                // A test that takes a whole file does not use all of it.
                let whole = tests && used.test && matches!(used.how, How::All | How::Folder);
                let files = once.follow(file, at, whole, |id| {
                    named[id] = true;
                    // Said again below when its class is what reaches it.
                    if !out.decls[id] {
                        out.by.entry(From::Decl(id)).or_insert(from);
                    }
                    if ready(id, &named, &out.decls) {
                        out.decls[id] = true;
                        queue.push_back(From::Decl(id));
                    }
                });
                for f in files {
                    if !out.files[f] && (tests || !self.files[f].test) {
                        out.files[f] = true;
                        out.by.entry(From::File(f)).or_insert(from);
                        queue.push_back(From::File(f));
                    }
                }
            }
        }
        out
    }

    /// What anything names, dead code and tests included.
    pub fn used(&self) -> Vec<bool> {
        let mut out = vec![false; self.decls.len()];
        let mut once = Once::new(self);
        for (file, facts) in self.files.iter().enumerate() {
            for at in 0..facts.uses.len() {
                once.follow(file, at, false, |id| out[id] = true);
            }
        }
        out
    }

    /// Where each of `wanted` is named, dead code and tests included.
    pub fn named_from<'g>(&'g self, wanted: &HashSet<Id>) -> Named<'g, 'a> {
        let mut asked = vec![false; self.words.len()];
        for id in wanted {
            for name in std::iter::once(&self.decl(*id).name).chain(&self.decl(*id).also) {
                asked[self.words[name.as_str()] as usize] = true;
            }
        }
        let mut out = Named { graph: self, words: HashMap::new(), direct: HashMap::new() };
        // What a word leads to otherwise than by its name is the same for many files.
        let mut known: HashMap<(How, Option<Lang>, &str, &str, bool), Vec<Id>> = HashMap::new();
        for (f, facts) in self.files.iter().enumerate() {
            let mut at = 0;
            // They stand in the order of their words, then of how each is said.
            for group in facts.uses.chunk_by(|a, b| a.how == b.how && a.word == b.word && a.via == b.via && a.mine == b.mine) {
                let (from, used, word) = (at, &group[0], self.spoken[f][at]);
                at += group.len();
                if !asked.get(word as usize).is_some_and(|a| *a) && !matches!(used.how, How::Default | How::All | How::Folder | How::Path) {
                    continue;
                }
                let by_name = matches!(used.how, How::Here | How::Bare | How::Member | How::Text);
                if by_name || used.how == How::Again {
                    out.words.entry(word).or_default().push(Says { file: f as u32, how: used.how, uses: (from as u32, at as u32) });
                }
                if by_name {
                    continue;
                }
                let folder = if used.how == How::Folder { text::folder(&facts.path) } else { "" };
                let find = || self.targets(f, used).0.into_iter().filter(|id| wanted.contains(id)).collect();
                let own;
                let found: &Vec<Id> = if matches!(used.how, How::Own(_)) {
                    own = find();
                    &own
                } else {
                    let placed = used.how == How::Again && facts.place().is_some();
                    known.entry((used.how, facts.lang.map(Lang::family), &used.word, folder, placed)).or_insert_with(find)
                };
                for id in found {
                    out.direct.entry(*id).or_default().push(Says { file: f as u32, how: used.how, uses: (from as u32, at as u32) });
                }
            }
        }
        out
    }
}

/// Uses followed where they lead. What a word says is for the most part the same in thousands of files: that is
/// followed once.
struct Once<'g, 'a> {
    graph: &'g Graph<'a>,
    /// Of each word, the ways in which it was followed as a name: three for each family of languages.
    names: Vec<u64>,
    /// How, in which languages, the word, the folder where it matters, and whether its files count alone or are opened
    /// by their place.
    said: HashSet<(How, Option<Lang>, &'g str, &'g str, bool, bool)>,
    /// A member held to a capitalised qualifier: the word, the family of
    /// languages, that qualifier, and whether it was reached by `self`.
    /// What stood for one type may not stand for another.
    held: HashSet<(Word, Lang, String, bool)>,
}

impl<'g, 'a> Once<'g, 'a> {
    fn new(graph: &'g Graph<'a>) -> Self {
        Self { graph, names: vec![0; graph.words.len()], said: HashSet::new(), held: HashSet::new() }
    }

    /// Gives to `reach` the declarations that a use may stand for, but for those already given for another file, and
    /// returns the files that it loads. `whole`: only the files.
    fn follow(&mut self, file: usize, at: usize, whole: bool, mut reach: impl FnMut(Id)) -> Vec<usize> {
        let graph = self.graph;
        let facts = &graph.files[file];
        let (used, word) = (&facts.uses[at], graph.spoken[file][at]);
        let way = match used.how {
            How::Here => return graph.near(file, used.how, word, &used.via, used.mine).map(reach).fold(Vec::new(), |none, ()| none),
            How::Own(_) => {
                graph.targets(file, used).0.into_iter().for_each(reach);
                return Vec::new();
            }
            How::Bare => 0,
            How::Member => 1,
            How::Text => 2,
            _ => {
                let folder = if used.how == How::Folder { text::folder(&facts.path) } else { "" };
                let placed = used.how == How::Again && facts.place().is_some();
                if !self.said.insert((used.how, facts.lang.map(Lang::family), &used.word, folder, whole, placed)) {
                    return Vec::new();
                }
                let (decls, files) = graph.targets(file, used);
                decls.into_iter().filter(|_| !whole).for_each(reach);
                return files;
            }
        };
        if word == NONE {
            return Vec::new();
        }
        graph.near(file, used.how, word, &used.via, used.mine).for_each(&mut reach);
        let family = facts.lang.map_or(Lang::C, Lang::family);
        // A capitalised qualifier holds the member to its own type, which
        // differs by file: what stood for one may not stand for another.
        let held = if used.how == How::Member {
            let segments: Vec<&str> = used.via.split(['.', ':']).filter(|s| !s.is_empty()).collect();
            segments.iter().position(|s| s.chars().next().is_some_and(char::is_uppercase)).map(|i| segments[i..].join("."))
        } else {
            None
        };
        if let Some(q) = held {
            if !self.held.insert((word, family, q, used.mine)) {
                return Vec::new();
            }
        } else {
            let bit = 1 << (family as u64 * 3 + way);
            if self.names[word as usize] & bit != 0 {
                return Vec::new();
            }
            // A file does not mean its own functions by `x.save`; another may.
            if used.how != How::Member || !binds(family) || graph.own(file, word).is_empty() {
                self.names[word as usize] |= bit;
            }
        }
        graph.far(file, used.how, word, &used.via, used.mine).for_each(&mut reach);
        if used.how == How::Text { graph.by_key[word as usize].clone() } else { Vec::new() }
    }
}

/// Who names it, whether as a test, and how.
pub type Naming = (From, bool, How);

/// Who names each of the declarations asked for: a name that thousands share is read once for all of them.
pub struct Named<'g, 'a> {
    graph: &'g Graph<'a>,
    /// By word, what each file says of it: [`Graph::stands`] tells of which declarations.
    words: HashMap<Word, Vec<Says>>,
    /// Uses that reach a declaration otherwise than by its name.
    direct: HashMap<Id, Vec<Says>>,
}

/// Uses of one word in a file, said the same way: the first, and where they end.
#[derive(Clone, Copy)]
struct Says {
    file: u32,
    how: How,
    uses: (u32, u32),
}

impl Named<'_, '_> {
    /// Once each, in the order of the files.
    pub fn of(&self, id: Id) -> Vec<Naming> {
        let graph = self.graph;
        let decl = graph.decl(id);
        let mut words: Vec<Word> = std::iter::once(&decl.name).chain(&decl.also).map(|name| graph.words[name.as_str()]).collect();
        words.sort_unstable();
        words.dedup();
        let by_name = words.iter().filter_map(|w| self.words.get(w)).flatten().filter(|s| {
            let first = graph.files[s.file as usize].uses.get(s.uses.0 as usize);
            graph.stands(s.file as usize, s.how, first.map_or("", |u| u.via.as_str()), first.is_some_and(|u| u.mine), id)
        });
        let mut all: Vec<Says> = self.direct.get(&id).into_iter().flatten().chain(by_name).copied().collect();
        all.sort_unstable_by_key(|says| (says.file, says.uses));
        let mut seen = HashSet::new();
        let each = |says: Says| {
            let file = says.file as usize;
            let uses = &graph.files[file].uses[says.uses.0 as usize..says.uses.1 as usize];
            uses.iter().map(move |used| (if used.from == NONE { From::File(file) } else { From::Decl(graph.first[file] + used.from as usize) }, used.test, used.how))
        };
        all.into_iter().flat_map(each).filter(|n| seen.insert(*n)).collect()
    }

    /// Whether a use that stands for this declaration does so by a type that holds it, follows it or is followed by it.
    pub(crate) fn surely(&self, id: Id) -> bool {
        if self.direct.contains_key(&id) {
            return true;
        }
        let graph = self.graph;
        let decl = graph.decl(id);
        let path = decl.path.replace("::", ".");
        let parent = path.rsplit_once('.').map_or("", |(h, _)| h);
        let mut words: Vec<Word> = std::iter::once(&decl.name).chain(&decl.also).map(|name| graph.words[name.as_str()]).collect();
        words.sort_unstable();
        words.dedup();
        words.iter().filter_map(|w| self.words.get(w)).flatten().any(|s| {
            let file = s.file as usize;
            let uses = &graph.files[file].uses[s.uses.0 as usize..s.uses.1 as usize];
            let first = uses.first();
            graph.stands(file, s.how, first.map_or("", |u| u.via.as_str()), first.is_some_and(|u| u.mine), id) && uses.iter().any(|u| graph.holds_type(id, parent, &u.via))
        })
    }
}

/// The uses of all the files, those of names that nothing here has left out: most are of libraries, and lead nowhere.
pub fn unfold(files: &mut [Facts]) {
    // A name imported or offered again under another stands for the first,
    // through several files: it is one more name of the declaration.
    let mut links: HashMap<(Option<Lang>, String), Vec<String>> = HashMap::new();
    for facts in files.iter() {
        for (alias, original) in &facts.renamed {
            let list = links.entry((facts.lang.map(Lang::family), original.clone())).or_default();
            if !list.contains(alias) {
                list.push(alias.clone());
            }
        }
    }
    if !links.is_empty() {
        for facts in files.iter_mut() {
            let family = facts.lang.map(Lang::family);
            for decl in &mut facts.decls {
                let mut next: Vec<String> = std::iter::once(&decl.name).chain(&decl.also).cloned().collect();
                while let Some(name) = next.pop() {
                    for alias in links.get(&(family, name)).into_iter().flatten() {
                        if *alias != decl.name && !decl.also.contains(alias) {
                            decl.also.push(alias.clone());
                            next.push(alias.clone());
                        }
                    }
                }
            }
        }
    }
    let said: Vec<read::Said> = files.iter_mut().map(|f| std::mem::take(&mut f.said)).collect();
    let uses: Vec<Vec<Use>> = {
        let known: HashSet<&str> = files.iter().flat_map(|f| f.decls.iter().flat_map(|d| std::iter::once(&d.name).chain(&d.also)).map(String::as_str).chain(keys(&f.path))).collect();
        said.into_iter().map(|said| said.unfold(|word, how| matches!(how, How::Own(_) | How::All | How::Folder | How::Path) || known.contains(word))).collect()
    };
    for (facts, uses) in files.iter_mut().zip(uses) {
        facts.uses = uses;
    }
}

/// `ex` holds `ex.internal`, not `example.com`.
fn within(module: &str, whole: &str) -> bool {
    module.strip_prefix(whole).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '/']))
}

/// `do_` + `save`: the piece must end where a word of the name does.
fn fits(name: &str, piece: &str, end: bool) -> bool {
    if name.len() <= piece.len() || piece.len() < 4 && !piece.contains('_') {
        return false;
    }
    if end {
        name.strip_suffix(piece).is_some_and(|rest| piece.starts_with('_') || piece.starts_with(char::is_uppercase) && rest.ends_with(|c: char| c.is_lowercase() || c.is_ascii_digit()))
    } else {
        name.strip_prefix(piece).is_some_and(|rest| piece.ends_with('_') || rest.starts_with(char::is_uppercase) && piece.ends_with(|c: char| c.is_lowercase()))
    }
}
