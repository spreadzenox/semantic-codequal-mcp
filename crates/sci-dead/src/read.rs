//! What one file declares and what it names, from its tree alone.
use crate::{frames, hosts, jvm, text};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const NONE: u32 = u32::MAX;

const SPECIAL: &str = "answers a template by its name";
const REOPENED: &str = "adds to a class of a library";

/// Words of the program itself, read back from what was kept.
mod fixed {
    use serde::{Deserialize, Deserializer};
    use std::cell::RefCell;
    use std::collections::HashSet;

    pub type Word = &'static str;

    thread_local! {
        static KNOWN: RefCell<HashSet<Word>> = RefCell::default();
    }

    /// There are a few of them: each is written once a thread, and stays.
    fn same(word: String) -> Word {
        KNOWN.with_borrow_mut(|known| match known.get(word.as_str()) {
            Some(word) => word,
            None => {
                let word: Word = word.leak();
                known.insert(word);
                word
            }
        })
    }

    pub fn word<'de, D: Deserializer<'de>>(from: D) -> Result<Word, D::Error> {
        String::deserialize(from).map(same)
    }

    pub fn third<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<(String, u32, Word)>, D::Error> {
        let all = Vec::<(String, u32, String)>::deserialize(from)?;
        Ok(all.into_iter().map(|(name, line, word)| (name, line, same(word))).collect())
    }
}

/// Who may name a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach {
    /// The function around it.
    Around,
    File,
    Folder,
    Project,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decl {
    pub name: String,
    /// `Class.method`
    pub path: String,
    #[serde(deserialize_with = "fixed::word")]
    pub kind: fixed::Word,
    pub span: (u32, u32),
    /// First and last line, decorators included, and the line that holds the name.
    pub lines: (u32, u32),
    pub line: u32,
    pub parent: u32,
    pub reach: Reach,
    /// Offered to other packages.
    pub public: bool,
    pub member: bool,
    pub test: bool,
    /// A test by itself, which its runner calls.
    pub case: bool,
    /// Called by something else than the code of the project, and what.
    pub root: Option<String>,
    /// Written by `export default`.
    pub default: bool,
    /// Signature without a body: a promise, not code.
    pub promise: bool,
    pub bases: Vec<String>,
    /// The module each of them is imported from, or nothing.
    pub from: Vec<String>,
    /// Its first value calls something: removing it may remove an effect.
    pub effect: bool,
    /// Parameters that the body never names, with their lines.
    pub unread: Vec<(String, u32)>,
    /// Other names that stand for it: the values of an enumeration of C.
    pub also: Vec<String>,
    /// The cases of an enumeration, by their names.
    #[serde(default)]
    pub cases: Vec<String>,
    /// A preview shows it: `@Preview`, a type that conforms to `PreviewProvider`.
    #[serde(default)]
    pub preview: bool,
    /// Not offered outside of its module, though all of it may name it.
    pub internal: bool,
    /// Written `val total get() = 1`, and called without an argument.
    pub accessor: bool,
    pub free: bool,
    /// Modules that its signature speaks of: an interface of theirs may ask for it.
    pub asks: Vec<String>,
    /// In the taken branch of a `#if 0` / `#if false`: never compiled.
    #[serde(default)]
    pub never: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum How {
    /// This very declaration of the file.
    Own(u32),
    /// A top-level name of the file.
    Here,
    Bare,
    Member,
    /// Inside a string, a page, a setting.
    Text,
    /// A module, by the last part of its path.
    Module,
    /// What a module offers by default.
    Default,
    /// Everything a module offers.
    All,
    /// Every module of a folder.
    Folder,
    /// A file of code, by the end of its path: `include_str!("res/plugin.ts")`.
    Path,
    /// Offered again under its name, which uses nothing.
    Again,
    /// Imported, then never named.
    Idle,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Use {
    pub word: String,
    pub how: How,
    /// Declaration it is written in, or `NONE`.
    pub from: u32,
    pub test: bool,
    /// Named to be called, not to be handed over.
    pub called: bool,
    /// What stands before it in a member, `OtherVm.OtherState` of
    /// `OtherVm.OtherState.Error`; empty when there is nothing, or a value.
    pub via: String,
    /// Reached by `self`, `this` or `$this`: its holder, or one over or under it, may hold it.
    pub mine: bool,
}

/// The uses of a file as they are kept: each word once.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Said {
    /// One after the other, and where each ends.
    words: String,
    ends: Vec<u32>,
    /// What stands before a word, in the same keeping; `u32::MAX` for none.
    vias: String,
    via_ends: Vec<u32>,
    /// The place of its word and of what stands before it, how, from where,
    /// whether as a test, as a call and by `self`.
    uses: Vec<(u32, u32, How, u32, bool, bool, bool)>,
}

impl Said {
    /// Those that are worth it, by their word and how it is said.
    pub fn unfold(self, keep: impl Fn(&str, How) -> bool) -> Vec<Use> {
        let starts = std::iter::once(&0).chain(&self.ends);
        let words: Vec<&str> = starts.zip(&self.ends).map(|(from, to)| self.words.get(*from as usize..*to as usize).unwrap_or("")).collect();
        let via_starts = std::iter::once(&0).chain(&self.via_ends);
        let vias: Vec<&str> = via_starts.zip(&self.via_ends).map(|(from, to)| self.vias.get(*from as usize..*to as usize).unwrap_or("")).collect();
        let kept = self.uses.iter().filter(|(word, _, how, ..)| keep(words[*word as usize], *how));
        let mut out: Vec<Use> = kept.map(|(word, via, how, from, test, called, mine)| Use { word: words[*word as usize].to_owned(), how: *how, from: *from, test: *test, called: *called, via: if *via == u32::MAX { String::new() } else { vias[*via as usize].to_owned() }, mine: *mine }).collect();
        out.shrink_to_fit();
        out
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Facts {
    pub path: String,
    pub lang: Option<Lang>,
    pub test: bool,
    pub decls: Vec<Decl>,
    /// In their order; once told in `said`, not here.
    #[serde(skip)]
    pub uses: Vec<Use>,
    pub said: Said,
    /// Lines of the names written in comments, and of those offered again.
    pub noted: HashMap<String, u32>,
    pub again: HashMap<String, u32>,
    /// Names imported or offered again under another: the new name, the one it had.
    #[serde(default)]
    pub renamed: Vec<(String, String)>,
    /// Modules that it offers again whole: `export * from './rows'`.
    pub stars: Vec<String>,
    /// A part of it could not be read: where a function ends is not sure.
    pub broken: bool,
    /// The same, when it is likely to be written wrong.
    pub unsound: bool,
    /// What stopped the reading for want of fuel, empty when nothing did.
    pub limit: String,
    /// Loading it does nothing but declare.
    pub quiet: bool,
    /// Python: nothing but assignments of names, imports and a docstring.
    pub only_names: bool,
    /// Beginnings and ends of names made at run time.
    pub made: Vec<(String, bool)>,
    pub lines: u32,
    /// Names of the environment and options of the command line it reads.
    #[serde(deserialize_with = "fixed::third")]
    pub settings: Vec<(String, u32, fixed::Word)>,
    /// Prefixes of environment names it reads by pieces: `NEXT_PUBLIC_` and a name.
    #[serde(default)]
    pub prefixes: Vec<String>,
    /// Modules it names, as the tree spells them.
    pub modules: Vec<String>,
    /// Its top-level names are its own.
    pub modular: bool,
    /// A framework of the project opens it by its place.
    pub opened: bool,
    /// Modules that only a test build reads.
    pub test_mods: Vec<String>,
    /// Modules it declares without limiting them to tests: `mod name;`.
    pub prod_mods: Vec<String>,
    /// It goes through the classes of the project to find some.
    pub scans: bool,
    /// It marks with `@Override` what answers a base.
    pub overrides: bool,
    /// What an extension of Swift adds to a type: the type, its base.
    pub adds: Vec<(String, String)>,
    /// Names of its modules and namespaces.
    pub spaces: Vec<String>,
    /// Where parts of pages are shown to who writes them.
    pub previews: Vec<(u32, u32)>,
    /// Classes given to a function of a module: the class, the module.
    pub handed: Vec<(String, String)>,
    /// `module.exports = Cart`: who asks for the module has it.
    pub whole: Option<String>,
    /// Names bound in this file, with a type known where it is.
    #[serde(default)]
    pub typed: Vec<Typed>,
    /// Members reached through a value made in place: span of the member, its name, the type made.
    #[serde(default)]
    pub receivers: Vec<(u32, u32, String, String)>,
}

impl Facts {
    /// Its uses in little room, until it is known which lead somewhere.
    pub fn fold(mut self) -> Self {
        let mut last = None;
        let mut vias: HashMap<String, u32> = HashMap::new();
        for used in std::mem::take(&mut self.uses) {
            if last.as_ref() != Some(&used.word) {
                self.said.words += &used.word;
                self.said.ends.push(self.said.words.len() as u32);
            }
            let via = if used.via.is_empty() {
                u32::MAX
            } else if let Some(at) = vias.get(&used.via) {
                *at
            } else {
                self.said.vias += &used.via;
                self.said.via_ends.push(self.said.vias.len() as u32);
                let at = self.said.via_ends.len() as u32 - 1;
                vias.insert(used.via.clone(), at);
                at
            };
            self.said.uses.push((self.said.ends.len() as u32 - 1, via, used.how, used.from, used.test, used.called, used.mine));
            last = Some(used.word);
        }
        self
    }

    /// Who opens it without being told by the code, if anybody.
    pub fn place(&self) -> Option<&'static str> {
        if self.opened { Some("opened by its framework") } else { frames::by_place(&self.path, self.lang?) }
    }
}

/// Where a name holds, from and to, and the declaration it is.
type Hold = (u32, u32, u32);

#[derive(Default)]
struct Scope {
    names: HashMap<String, Vec<Hold>>,
}

impl Scope {
    fn add(&mut self, name: &str, hold: Hold) {
        self.names.entry(name.to_owned()).or_default().push(hold);
    }

    /// The declaration that a name stands for at this place, `NONE` for a variable.
    fn at(&self, name: &str, at: u32) -> Option<u32> {
        let holds = self.names.get(name)?;
        holds.iter().filter(|(from, to, _)| *from <= at && at < *to).map(|h| h.2).min()
    }
}

/// A name bound in a file, and the type it is known to have there, when it has one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Typed {
    pub name: String,
    /// Span it holds in.
    pub span: (u32, u32),
    /// Where it is bound.
    pub at: u32,
    /// Its type, from its first capitalised part.
    pub ty: Option<String>,
}

/// The known type of `name` at `at`: the innermost binding before it, when its type is known.
pub(crate) fn typed_at(names: &[Typed], name: &str, at: u32) -> Option<String> {
    let same = |held: &str| held == name || held == name.trim_start_matches('$') || name == held.trim_start_matches('$');
    let mut best: Option<&Typed> = None;
    for entry in names.iter().filter(|t| same(&t.name) && t.span.0 <= at && at < t.span.1 && t.at <= at) {
        let better = match best {
            None => true,
            Some(held) => entry.span.1 - entry.span.0 < held.span.1 - held.span.0 || entry.span.1 - entry.span.0 == held.span.1 - held.span.0 && entry.at > held.at,
        };
        if better {
            best = Some(entry);
        }
    }
    best.and_then(|b| b.ty.clone())
}

/// A type written plainly, from its first capitalised part: `pkg.Type`, `Outer.Inner`.
pub(crate) fn type_path(written: &str) -> Option<String> {
    let mut written = written.trim();
    loop {
        let stripped = written.trim_start_matches(['&', '*', '^']).trim_start();
        let stripped = ["mut ", "ref ", "const ", "readonly "].iter().find_map(|p| stripped.strip_prefix(p).map(str::trim_start)).unwrap_or(stripped);
        if stripped == written {
            break;
        }
        written = stripped;
    }
    // `Type<T>` stands for Type; a slice, a choice and a sentence do not stand for one type.
    let head = written.split('<').next().unwrap_or("").trim().trim_end_matches(['?', '!', '*', '&']);
    if head.is_empty() || head.contains(['[', '(', '|']) || head.split_whitespace().count() > 1 {
        return None;
    }
    let segments: Vec<&str> = head.split(['.', ':']).filter(|s| !s.is_empty()).collect();
    if segments.is_empty() || !segments.iter().all(|s| s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))) {
        return None;
    }
    let first = segments.iter().position(|s| s.chars().next().is_some_and(char::is_uppercase))?;
    Some(segments[first..].join("."))
}

/// The type made by a value: `Type()`, `new Type()`, `Type::new()`, a written `Type { … }`.
pub(crate) fn made_type(tree: &Tree, source: &str, value: NodeId) -> Option<String> {
    let node = *tree.node(value);
    if node.kind == Kind::Composite {
        let written = tree.name(value);
        let written = if written.is_empty() { source.get(node.start as usize..node.end as usize).unwrap_or("") } else { written };
        return type_path(written);
    }
    if node.kind != Kind::Call {
        return None;
    }
    let callee = tree.child(value, Role::Callee)?;
    let slice = |id: NodeId| source.get(tree.node(id).start as usize..tree.node(id).end as usize).unwrap_or("");
    let mut written = tree.name(callee).to_owned();
    if written.is_empty() {
        written = slice(callee).trim_start().trim_start_matches("new ").trim_start().to_owned();
    }
    if tree.node(callee).kind == Kind::Member {
        // `Type::new()`: the object is the type made.
        if written.rsplit(['.', ':']).next() == Some("new") {
            let object = tree.child(callee, Role::Object)?;
            let object = tree.name(object);
            let object = if object.is_empty() { slice(tree.child(callee, Role::Object)?) } else { object };
            return type_path(object);
        }
        return None;
    }
    // A name of the call in the source may hold `new Type` where the tree holds only Type.
    let plain = slice(callee).trim_start().strip_prefix("new ").map(str::trim_start);
    plain.and_then(type_path).or_else(|| type_path(&written))
}

/// The first word of a written name, as scopes hold it: `$` starts every variable of PHP.
fn bare_name(lang: Lang, word: &str) -> &str {
    let word = text::words(word).next().map_or("", |(_, w)| w);
    let word = word.trim_start_matches(['*', '&']);
    if lang == Lang::Php { word.trim_start_matches('$') } else { word }
}

/// Names bound in a tree, with a type known from a parameter, a declaration or a value made there.
pub(crate) fn typed_names(tree: &Tree, source: &str) -> Vec<Typed> {
    fn walk(tree: &Tree, source: &str, id: NodeId, scopes: &mut Vec<(u32, u32)>, out: &mut Vec<Typed>) {
        let node = *tree.node(id);
        let pushed = matches!(node.kind, Kind::Function | Kind::Block | Kind::Class);
        if pushed {
            scopes.push((node.start, node.end));
        }
        let span = scopes.last().copied().unwrap_or((0, source.len() as u32));
        match node.kind {
            Kind::Param if node.sym != sci_uast::NONE => {
                let name = bare_name(tree.lang, tree.name(id));
                if !name.is_empty() {
                    let ty = tree.child(id, Role::Type).and_then(|t| type_path(tree.name(t)));
                    out.push(Typed { name: name.to_owned(), span, at: node.start, ty });
                }
            }
            Kind::Let | Kind::Assign => {
                let targets: Vec<NodeId> = tree.with_role(id, Role::Target).collect();
                if targets.len() == 1 && tree.node(targets[0]).kind == Kind::Name {
                    let name = bare_name(tree.lang, tree.name(targets[0]));
                    if !name.is_empty() {
                        let value = tree.child(id, Role::Value);
                        let plain = value.filter(|v| matches!(tree.node(*v).kind, Kind::Name | Kind::Member)).and_then(|v| type_path(tree.name(v)));
                        let ty = tree
                            .child(id, Role::Type)
                            .and_then(|t| type_path(tree.name(t)))
                            .or_else(|| tree.child(targets[0], Role::Type).and_then(|t| type_path(tree.name(t))))
                            .or_else(|| value.and_then(|v| made_type(tree, source, v)))
                            .or(plain);
                        out.push(Typed { name: name.to_owned(), span, at: node.start, ty });
                    }
                }
            }
            _ => {}
        }
        for child in tree.children(id).collect::<Vec<_>>() {
            walk(tree, source, child, scopes, out);
        }
        if pushed {
            scopes.pop();
        }
    }
    let mut out = Vec::new();
    walk(tree, source, 0, &mut Vec::new(), &mut out);
    out
}

/// Members reached through a value made in place, by the span of the member: `Type().name`.
pub(crate) fn made_receivers(tree: &Tree, source: &str) -> Vec<(u32, u32, String, String)> {
    let mut out = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = *tree.node(id);
        if node.kind != Kind::Member {
            continue;
        }
        let Some(object) = tree.child(id, Role::Object).filter(|o| tree.node(*o).kind == Kind::Call) else { continue };
        if let Some(ty) = made_type(tree, source, object) {
            out.push((node.start, node.end, tree.name(id).to_owned(), ty));
        }
    }
    out
}

struct Reader<'a> {
    tree: &'a Tree,
    source: &'a str,
    lang: Lang,
    /// Its top-level names belong to it.
    modular: bool,
    starts: Vec<u32>,
    out: Facts,
    seen: HashSet<Use>,
    /// Constants whose value may start something.
    started: Vec<u32>,
    /// `static Up_f = class UpCommand {}`: the field is what people name, `UpCommand` is only seen inside.
    lent: HashSet<NodeId>,
    scopes: Vec<Scope>,
    top: HashSet<String>,
    /// Names a Rust pattern may take for a constant, a static or a unit struct of this file.
    held: HashSet<String>,
    exported: HashSet<String>,
    /// Names that `export default` offers.
    defaults: HashSet<String>,
    /// Local name of an import: name in its module, module.
    imports: HashMap<String, (String, String)>,
    named: HashSet<String>,
    nodes: HashMap<NodeId, u32>,
    /// The type of the `impl` being read, when another file declares it.
    outside: String,
    /// Names bound in this file, with a type known where it is.
    typed: Vec<Typed>,
    parents: Vec<NodeId>,
}

#[derive(Clone, Copy)]
struct Place {
    decl: u32,
    /// The class whose body this is.
    class: u32,
    at: At,
    test: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    Top,
    Class,
    Inside,
}

/// Languages whose frameworks are known well enough to say that nobody names
/// a declaration. The others are read for what they use.
pub fn known(lang: Lang) -> bool {
    speaks(lang) || cfg!(test)
}

fn speaks(_: Lang) -> bool {
    true
}

/// Languages where a declaration says who may name it, and a base asks by name.
pub fn stated(lang: Lang) -> bool {
    matches!(lang, Lang::Java | Lang::Kotlin | Lang::Swift)
}

/// Languages whose files bind every name they use.
pub fn binds(lang: Lang) -> bool {
    matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript)
}

/// Where the comments of a source stand.
pub fn comments(lang: Lang, source: &str) -> Vec<(usize, usize)> {
    let form = text::Form { hash: hash(lang), rust: lang == Lang::Rust, php: lang == Lang::Php, regex: script(lang), go: lang == Lang::Go, raw: matches!(lang, Lang::C | Lang::Cpp | Lang::Swift) };
    text::comments(source, form)
}

fn script(lang: Lang) -> bool {
    matches!(lang, Lang::JavaScript | Lang::TypeScript)
}

fn hash(lang: Lang) -> bool {
    matches!(lang, Lang::Python | Lang::Ruby)
}

pub fn read(path: &str, source: &str) -> Option<Facts> {
    read_as(path, source, text::is_test(path))
}

/// Read as a test or not, whatever its path says.
pub fn read_as(path: &str, source: &str, test: bool) -> Option<Facts> {
    read_tree(path, source, test, &sci_langs::read(path, source)?)
}

/// The same from a tree already read.
pub(crate) fn read_tree(path: &str, source: &str, test: bool, tree: &sci_uast::Tree) -> Option<Facts> {
    let lang = tree.lang;
    let mut starts = vec![0];
    starts.extend(source.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1));
    let (test_mods, prod_mods) = if lang == Lang::Rust { mods(source) } else { (Vec::new(), Vec::new()) };
    let typed = typed_names(tree, source);
    let facts = Facts {
        path: path.to_owned(),
        lang: Some(lang),
        test,
        lines: source.lines().count() as u32,
        quiet: true,
        test_mods,
        prod_mods,
        scans: frames::scans(lang, source),
        overrides: source.contains("@Override"),
        broken: tree.coverage().unread > 0,
        unsound: sci_engine::broken::unsound(lang, &tree.unread, source.len()),
        limit: tree.limit.clone(),
        typed: typed.clone(),
        receivers: made_receivers(tree, source),
        ..Facts::default()
    };
    let mut reader = Reader {
        tree,
        source,
        lang,
        modular: false,
        starts,
        out: facts,
        seen: HashSet::new(),
        started: Vec::new(),
        lent: HashSet::new(),
        scopes: Vec::new(),
        top: HashSet::new(),
        held: HashSet::new(),
        exported: HashSet::new(),
        defaults: HashSet::new(),
        imports: HashMap::new(),
        named: HashSet::new(),
        nodes: HashMap::new(),
        outside: String::new(),
        typed,
        parents: tree.parents(),
    };
    reader.file();
    Some(reader.out)
}

impl Reader<'_> {
    /// `$` starts every variable of PHP; elsewhere it is part of the name.
    fn bare<'w>(&self, word: &'w str) -> &'w str {
        if self.lang == Lang::Php { word.trim_start_matches('$') } else { word }
    }

    fn line(&self, at: u32) -> u32 {
        self.starts.partition_point(|s| *s <= at) as u32
    }

    fn slice(&self, from: u32, to: u32) -> &str {
        self.source.get(from as usize..to as usize).unwrap_or("")
    }

    /// In the taken branch of a `#if 0` / `#if false`: never compiled.
    fn never(&self, id: NodeId) -> bool {
        let mut below = id;
        let mut up = self.parents[below as usize];
        while up != NONE {
            if self.tree.node(up).kind == Kind::If && self.tree.node(up).op == Op::Preproc && self.tree.child(up, Role::Then) == Some(below) {
                if let Some(cond) = self.tree.child(up, Role::Cond) {
                    let node = self.tree.node(cond);
                    // Swift spans the whole directive: `#if false`.
                    let raw = self.slice(node.start, node.end).trim();
                    let raw = raw.strip_prefix("#elseif").or_else(|| raw.strip_prefix("#if")).unwrap_or(raw).trim();
                    if matches!(raw.trim_matches(['(', ')']), "0" | "false") {
                        return true;
                    }
                }
            }
            below = up;
            up = self.parents[up as usize];
        }
        false
    }

    fn file(&mut self) {
        let test = self.out.test;
        self.modular = self.lang == Lang::Python || script(self.lang) && self.is_module();
        self.out.modular = self.modular;
        let only_names = self.lang == Lang::Python && self.only_names();
        self.out.only_names = only_names;
        self.collect_top(0);
        self.collect_exports();
        let place = Place { decl: NONE, class: NONE, at: At::Top, test };
        for child in self.tree.children(0).collect::<Vec<_>>() {
            self.visit(child, place);
        }
        for decl in &mut self.out.decls {
            if decl.parent == NONE && self.defaults.contains(&decl.name) {
                (decl.default, decl.public, decl.reach) = (true, true, Reach::Project);
            }
        }
        if self.lang == Lang::Go {
            for (name, word) in crate::docs::answers(self.source) {
                let modules: Vec<String> = self.imports.get(word).map(|i| i.1.clone()).into_iter().chain(self.out.modules.iter().filter(|m| called(m, word)).cloned()).take(1).collect();
                self.out.handed.extend(modules.into_iter().map(|m| (name.to_owned(), m)));
            }
        }
        self.starts();
        self.idle();
        self.missed();
        self.settings();
        self.made_members();
        self.gobject();
        self.out.uses = std::mem::take(&mut self.seen).into_iter().collect();
        self.out.uses.sort_unstable();
    }

    /// `G_DEFINE_TYPE(Widget, widget, ...)`: the macro writes `widget_get_type`
    /// and calls `widget_class_init` and `widget_init` from it. The other macros
    /// of the family call the names their arguments or their prefix give.
    fn gobject(&mut self) {
        if !matches!(self.lang, Lang::C | Lang::Cpp) {
            return;
        }
        // Comments and texts hold no macro call: blank them, keeping places.
        let mut clean = self.source.as_bytes().to_vec();
        for (from, to) in comments(self.lang, self.source) {
            let end = clean.len();
            for b in &mut clean[from.min(end)..to.min(end)] {
                *b = b' ';
            }
        }
        let mut i = 0;
        while i < clean.len() {
            if matches!(clean[i], b'"' | b'\'') {
                let q = clean[i];
                i += 1;
                while i < clean.len() && clean[i] != q {
                    if clean[i] == b'\\' {
                        clean[i] = b' ';
                        i += 1;
                    }
                    if i < clean.len() {
                        clean[i] = b' ';
                        i += 1;
                    }
                }
                i += 1;
                continue;
            }
            i += 1;
        }
        let clean = String::from_utf8_lossy(&clean).into_owned();
        let bytes = clean.as_bytes();
        let mut wanted: Vec<String> = Vec::new();
        let mut called: Vec<String> = Vec::new();
        for (at, word) in text::words(&clean) {
            let kind = match word {
                "G_DEFINE_TYPE" | "G_DEFINE_TYPE_WITH_PRIVATE" | "G_DEFINE_TYPE_WITH_CODE" | "G_DEFINE_ABSTRACT_TYPE" | "G_DEFINE_FINAL_TYPE"
                | "G_DEFINE_DYNAMIC_TYPE" | "G_DEFINE_DYNAMIC_TYPE_WITH_CODE" => 1,
                "G_DEFINE_INTERFACE" => 2,
                "G_DEFINE_BOXED_TYPE" => 3,
                "G_DEFINE_AUTOPTR_CLEANUP_FUNC" => 4,
                "G_DEFINE_QUARK" => 5,
                _ => continue,
            };
            let mut i = at + word.len();
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'\\') {
                i += 1;
            }
            if bytes.get(i) != Some(&b'(') {
                continue;
            }
            i += 1;
            let mut args: Vec<String> = Vec::new();
            let mut start = i;
            let (mut paren, mut other) = (1i32, 0i32);
            let mut closed = false;
            while i < bytes.len() {
                match bytes[i] {
                    b'(' => paren += 1,
                    b')' => {
                        paren -= 1;
                        if paren == 0 {
                            args.push(clean[start..i].to_owned());
                            closed = true;
                            break;
                        }
                    }
                    b'[' | b'{' => other += 1,
                    b']' | b'}' => other -= 1,
                    b',' if paren == 1 && other == 0 => {
                        args.push(clean[start..i].to_owned());
                        start = i + 1;
                    }
                    _ => {}
                }
                i += 1;
            }
            if !closed {
                continue;
            }
            let arg = |n: usize| args.get(n).and_then(|a| text::words(a).next()).map(|(_, w)| w.to_owned());
            match kind {
                1 => {
                    if let Some(p) = arg(1) {
                        called.push(format!("{p}_get_type"));
                        wanted.push(format!("{p}_class_init"));
                        wanted.push(format!("{p}_init"));
                    }
                }
                2 => {
                    if let Some(p) = arg(1) {
                        called.push(format!("{p}_get_type"));
                        wanted.push(format!("{p}_default_init"));
                    }
                }
                3 => {
                    if let Some(p) = arg(1) {
                        called.push(format!("{p}_get_type"));
                    }
                    for n in [2, 3] {
                        if let Some(f) = arg(n) {
                            wanted.push(f.clone());
                            called.push(f);
                        }
                    }
                }
                4 => {
                    if let Some(f) = arg(1) {
                        wanted.push(f.clone());
                        called.push(f);
                    }
                }
                _ => {
                    if let Some(f) = arg(0) {
                        wanted.push(f.clone());
                        called.push(f);
                    }
                }
            }
        }
        let place = Place { decl: NONE, class: NONE, at: At::Top, test: self.out.test };
        for name in &called {
            self.emit(name, How::Bare, place, false);
        }
        for decl in &mut self.out.decls {
            if wanted.contains(&decl.name) {
                decl.root.get_or_insert_with(|| "called by a macro that defines its type".into());
            }
        }
    }

    /// Nothing but assignments of names, imports and a docstring at the top.
    fn only_names(&self) -> bool {
        let (mut named, mut only) = (false, true);
        for child in self.tree.children(0) {
            let node = *self.tree.node(child);
            match node.kind {
                Kind::Import | Kind::Literal if node.kind == Kind::Import || node.op == Op::Str => {}
                Kind::Let | Kind::Assign => {
                    let targets: Vec<_> = self.tree.with_role(child, Role::Target).collect();
                    let names = !targets.is_empty() && targets.iter().all(|t| matches!(self.tree.node(*t).kind, Kind::Name | Kind::Map | Kind::List | Kind::Tuple));
                    named |= names;
                    only &= names;
                }
                _ => only = false,
            }
        }
        only && named
    }

    fn is_module(&self) -> bool {
        (0..self.tree.nodes.len() as NodeId).any(|id| {
            let node = self.tree.node(id);
            node.kind == Kind::Import
                || node.is(flag::DEFAULT) && node.kind != Kind::Case
                || matches!(node.kind, Kind::Function | Kind::Let | Kind::Class) && self.exports_here(node.start)
                || self.exports_object(id)
        })
    }

    /// `const _game = new Phaser.Game(config);`: nobody needs the name, the program needs the call.
    fn starts(&mut self) {
        for id in std::mem::take(&mut self.started) {
            let decl = &mut self.out.decls[id as usize];
            if decl.reach == Reach::File && decl.root.is_none() && !self.seen.iter().any(|u| u.word == decl.name && (u.how == How::Own(id) || u.how == How::Here)) {
                decl.root = Some("what makes it may be what the program starts".into());
                self.out.quiet = false;
            }
        }
    }

    /// A preloader of BepInEx, Doorstop or Pulsar: `TargetDLLs` says which libraries, `Patch` changes them.
    fn patches_a_library(&self, id: NodeId, name: &str, kind: &str) -> bool {
        let node = self.tree.node(id);
        self.source.contains("TargetDLLs") && self.source.contains("AssemblyDefinition")
            && (matches!(name, "TargetDLLs" | "Patch" | "Initialize" | "Finish") || kind == "class" && self.slice(node.start, node.end).contains("TargetDLLs"))
    }

    /// `export function f`, not the method `exportRows() {}`.
    fn exports_here(&self, start: u32) -> bool {
        self.slice(start, start + 7).strip_prefix("export").is_some_and(|rest| !rest.starts_with(text::is_word))
    }

    /// `exports`, `module.exports`
    fn exports_object(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        script(self.lang)
            && (node.kind == Kind::Name && self.tree.name(id) == "exports"
                || node.kind == Kind::Member
                    && self.tree.name(id) == "exports"
                    && self.tree.child(id, Role::Object).is_some_and(|o| self.tree.name(o) == "module"))
    }

    /// Names declared at the top, through what only groups statements.
    fn collect_top(&mut self, id: NodeId) {
        for child in self.tree.children(id).collect::<Vec<_>>() {
            let node = self.tree.node(child);
            match node.kind {
                Kind::Function => {
                    self.top.insert(self.tree.name(child).to_owned());
                }
                Kind::Class if node.op == Op::Namespace => {
                    self.collect_top(child);
                }
                Kind::Class if node.op != Op::Impl => {
                    let name = self.tree.name(child).to_owned();
                    self.top.insert(name.clone());
                    // A unit struct, called by its name alone in a pattern.
                    if self.lang == Lang::Rust && node.op == Op::Struct && self.tree.child(child, Role::Body).is_none() {
                        self.held.insert(name);
                    }
                }
                Kind::Let | Kind::Assign => {
                    let mut names = Vec::new();
                    for target in self.tree.with_role(child, Role::Target) {
                        self.targets(target, &mut names);
                    }
                    let names: Vec<String> = names.into_iter().map(|id| self.tree.name(id).to_owned()).collect();
                    self.top.extend(names.iter().cloned());
                    if self.lang == Lang::Rust && (node.is(flag::VALUED) || node.is(flag::STATIC)) {
                        self.held.extend(names);
                    }
                }
                Kind::Import if self.lang == Lang::Rust && self.tree.name(child) != "self" => {
                    for name in self.tree.children(child) {
                        let local = self.tree.child(name, Role::Target).unwrap_or(name);
                        let word = self.tree.name(local);
                        // Only a name in the shape of a constant or a type can stand in a pattern.
                        if word.starts_with(|c: char| c.is_uppercase()) {
                            self.held.insert(word.to_owned());
                        }
                    }
                }
                Kind::If | Kind::Try | Kind::Block | Kind::Catch | Kind::With => self.collect_top(child),
                _ => {}
            }
        }
    }

    /// Names that an assignment or a pattern binds.
    fn targets(&self, id: NodeId, out: &mut Vec<NodeId>) {
        crate::lost::targets(&self.tree, id, out);
    }

    /// What `export { a }`, `module.exports = { a }` and `__all__` offer.
    fn collect_exports(&mut self) {
        for id in self.tree.children(0).collect::<Vec<_>>() {
            let node = *self.tree.node(id);
            if script(self.lang) && node.kind == Kind::ScopeDecl {
                for inner in self.tree.subtree(id).skip(1) {
                    if self.tree.node(inner).kind == Kind::Entry && self.tree.name(inner) == "default" {
                        self.defaults.extend(self.tree.child(inner, Role::Value).map(|v| self.tree.name(v).to_owned()));
                    }
                    if self.tree.node(inner).kind == Kind::Name {
                        self.exported.insert(self.tree.name(inner).to_owned());
                    }
                }
            } else if script(self.lang) && node.kind == Kind::Let && node.is(flag::DEFAULT) {
                let value = self.tree.child(id, Role::Value).filter(|v| self.tree.node(*v).kind == Kind::Name);
                self.defaults.extend(value.map(|v| self.tree.name(v).to_owned()));
            } else if node.kind == Kind::Assign && self.tree.child(id, Role::Target).is_some_and(|t| self.exports_object(t)) {
                let Some(value) = self.tree.child(id, Role::Value) else { continue };
                let mut names = Vec::new();
                match self.tree.node(value).kind {
                    // `module.exports = Cart`, `module.exports = class Cart {}`
                    Kind::Name | Kind::Class if !self.tree.name(value).is_empty() => {
                        self.out.whole = Some(self.tree.name(value).to_owned());
                        names.push(value);
                    }
                    Kind::Map => {
                        for entry in self.tree.children(value) {
                            let Some(v) = self.tree.child(entry, Role::Value).filter(|v| self.tree.node(*v).kind == Kind::Name) else { continue };
                            names.push(v);
                            // `endpointCount: _countEndpoints`: the name others ask for, and the one here.
                            let key = self.tree.child(entry, Role::Key).map_or_else(|| self.tree.name(entry).to_owned(), |k| self.tree.name(k).trim_matches(['"', '\'']).to_owned());
                            let original = self.tree.name(v).to_owned();
                            if !key.is_empty() && key != original {
                                let pair = (key, original);
                                if !self.out.renamed.contains(&pair) {
                                    self.out.renamed.push(pair);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                self.exported.extend(names.into_iter().map(|n| self.tree.name(n).to_owned()));
            }
        }
    }

    fn emit(&mut self, word: &str, how: How, place: Place, called: bool) {
        self.emit_via(word, how, place, called, "", false);
    }

    fn emit_via(&mut self, word: &str, how: How, place: Place, called: bool, via: &str, mine: bool) {
        if word.is_empty() || word == "_" || word.len() > 120 {
            return;
        }
        let via = if via.len() > 120 { "" } else { via };
        self.seen.insert(Use { word: word.to_owned(), how, from: place.decl, test: place.test, called, via: via.to_owned(), mine });
    }

    /// The class around a place, by its path; a method written outside its class tells it by its own path.
    fn home(&self, place: Place) -> Option<String> {
        let mut at = if place.class != NONE { place.class } else { place.decl };
        while at != NONE {
            let decl = &self.out.decls[at as usize];
            if matches!(decl.kind, "class" | "type") {
                return Some(decl.path.clone());
            }
            at = decl.parent;
        }
        let decl = self.out.decls.get(place.decl as usize)?;
        let (head, _) = decl.path.rsplit_once(['.', ':'])?;
        Some(head.trim_end_matches(':').to_owned())
    }

    fn declare(&mut self, id: NodeId, name: &str, kind: &'static str, place: Place) -> u32 {
        if let Some(known) = self.nodes.get(&id) {
            return *known;
        }
        let mut node = *self.tree.node(id);
        if self.lang == Lang::Kotlin && node.is(flag::ACCESSOR) {
            node.start = self.property(node.start, name);
        }
        let index = self.out.decls.len() as u32;
        self.nodes.insert(id, index);
        let prefixed = format!("{}.{name}", self.outside);
        let name = if place.at == At::Class && place.class == NONE && !self.outside.is_empty() { prefixed.as_str() } else { name };
        // `T.m`, `ns.T.m`: a method written outside of its class.
        let (owner, name) = match name.rsplit_once('.') {
            Some((owner, last)) if !script(self.lang) => (Some(owner), last),
            _ => (None, name),
        };
        // In Ruby every function is a method, those of a module too.
        let member = place.at == At::Class || owner.is_some() || self.lang == Lang::Ruby && kind == "function";
        let above = if place.at == At::Class && place.class != NONE { place.class } else { place.decl };
        let body = self.tree.child(id, Role::Body).map_or(node.end, |b| self.tree.node(b).start);
        let head = self.slice(node.start, body.min(node.start + 600)).to_owned();
        let mut before = head.split_once(name).map_or(head.as_str(), |(a, _)| a).to_owned();
        if matches!(self.lang, Lang::C | Lang::Cpp) {
            // `static` may stand on the line above, where a macro hides it.
            before.push(' ');
        }
        if stated(self.lang) && node.kind == Kind::Let {
            // The node of a field starts at its name.
            before.insert_str(0, self.front(node.start));
        }
        let says = |word: &str| text::words(&before).any(|(_, w)| w == word);
        // `private(set) var`: read from everywhere.
        let private = (node.is(flag::PRIVATE) || says("private") || says("fileprivate")) && !before.contains("private(set)") || name.starts_with('#');
        // `export let a, b;`: the second name has the word far before it.
        let led = script(self.lang) && node.kind == Kind::Let && {
            let before = self.source.get(..node.start as usize).unwrap_or("");
            before[before.rfind([';', '\n', '}']).map_or(0, |n| n + 1)..].trim_start().starts_with("export ")
        };
        let export = script(self.lang) && (led || self.exports_here(node.start) || self.exported.contains(name));
        let reach = match self.lang {
            // `included do def self.find … end end`: Ruby keeps no function for its block.
            _ if place.at == At::Inside && !(self.lang == Lang::Ruby && kind == "function" || self.lang == Lang::Kotlin && self.constructs(place.decl)) => Reach::Around,
            Lang::Python => Reach::Project,
            Lang::JavaScript | Lang::TypeScript if member => {
                if private || name.starts_with('#') { Reach::File } else { Reach::Project }
            }
            Lang::JavaScript | Lang::TypeScript => {
                if self.modular && !export && !node.is(flag::DEFAULT) { Reach::File } else { Reach::Project }
            }
            Lang::Go if !name.chars().next().is_some_and(char::is_uppercase) => Reach::Folder,
            Lang::C | Lang::Cpp if !member && says("static") && !matches!(text::file_name(&self.out.path).rsplit('.').next(), Some("h" | "hpp" | "hh" | "hxx" | "inl" | "ipp" | "tcc" | "inc")) => Reach::File,
            _ if private && stated(self.lang) => Reach::File,
            _ => Reach::Project,
        };
        let public = match self.lang {
            Lang::JavaScript | Lang::TypeScript => !private && (member || export || node.is(flag::DEFAULT) || !self.modular),
            Lang::Go => reach == Reach::Project,
            // `#[macro_export]` puts a macro at the root of the crate, whatever module holds it.
            Lang::Rust => says("pub") && !before.contains("pub(") || place.class != NONE && !private || self.tree.with_role(id, Role::Decorator).any(|d| self.tree.name(d) == "macro_export"),
            Lang::CSharp => says("public") || says("protected"),
            Lang::Php | Lang::Ruby => !private,
            Lang::Python => !name.starts_with('_'),
            Lang::C | Lang::Cpp => reach == Reach::Project && !private,
            // What an interface holds is public without a word.
            Lang::Java => says("public") || says("protected") || above != NONE && self.out.decls[above as usize].kind == "type",
            Lang::Kotlin | Lang::Swift => !private,
        };
        let mut bases: Vec<String> = Vec::new();
        let mut from: Vec<String> = Vec::new();
        for base in self.tree.with_role(id, Role::Base) {
            let written = self.tree.name(base);
            let bare = written.split(['<', '(', '[']).next().unwrap_or("");
            let last = text::words(bare).last().map_or("", |w| w.1);
            // A base made by a call: only what is called tells anything.
            let last = if last.is_empty() { self.tree.child(base, Role::Object).or(self.tree.child(base, Role::Callee)).map_or("?", |o| self.tree.name(o)) } else { last };
            // `import Handler as Base`: the name it has at home.
            let bare = text::words(bare).next().map_or("", |w| w.1);
            let mut first = base;
            while let Some(object) = self.tree.child(first, Role::Object) {
                first = object;
            }
            let first = if first == base { bare } else { self.tree.name(first) };
            let (last, module) = match self.imports.get(bare) {
                Some((name, module)) => (if bare == last && !matches!(name.as_str(), "" | "*" | "default") { name.clone() } else { last.to_owned() }, module.clone()),
                // `protocol.Protocol`, from `twisted.internet`.
                None if first != last && self.imports.contains_key(first) => (last.to_owned(), self.imports[first].1.clone()),
                // `Nokogiri::XML::SAX::Document` is not our `Document`.
                None if matches!(self.lang, Lang::Ruby | Lang::Cpp | Lang::CSharp) && first != last => (last.to_owned(), format!("::{first}")),
                None => (last.to_owned(), String::new()),
            };
            bases.push(last);
            from.push(module);
        }
        let mut root = None;
        let mut test = place.test;
        let mut preview = false;
        let mut case = test && kind == "function" && crate::suites::named(self.lang, name);
        let mut marks: Vec<(String, NodeId)> = self.tree.with_role(id, Role::Decorator).map(|d| (self.tree.name(d).to_owned(), d)).collect();
        if marks.is_empty() && self.lang == Lang::Kotlin {
            marks = self.marks_above(node.start, &before).into_iter().map(|m| (m, id)).collect();
        }
        for (named, decorator) in &marks {
            let (named, decorator) = (named.as_str(), *decorator);
            // `@Serializable class Sent : Event()`: a text says which one to make.
            let made = named == "Serializable" && self.lang == Lang::Kotlin && !bases.is_empty();
            if frames::tests(named) || named == "cfg" && for_tests(self.slice(self.tree.node(decorator).start, self.tree.node(decorator).end)) {
                test = true;
                preview |= jvm::preview(named);
                case |= kind == "function" && !matches!(named.rsplit('.').next(), Some("cfg" | "fixture")) && !crate::suites::prepares(named);
            } else if (made || !frames::passive(self.lang, named)) && root.is_none() {
                root = Some(format!("marked `{named}`"));
            }
        }
        test |= bases.iter().any(|b| b == "PreviewProvider");
        preview |= bases.iter().any(|b| b == "PreviewProvider");
        if root.is_none() {
            root = frames::by_name(self.lang, name, kind, member).map(str::to_owned);
        }
        if root.is_none() && self.lang == Lang::CSharp && member && frames::patches(name) && self.source.contains("Harmony") {
            root = Some("called by Harmony, for the method it changes".into());
        }
        if root.is_none() && self.lang == Lang::CSharp && self.patches_a_library(id, name, kind) {
            root = Some("called by a loader of plugins, which finds it by its names".into());
        }
        if root.is_none() && kind == "function" && matches!(self.lang, Lang::Java | Lang::Kotlin) {
            root = jvm::handed(&head).map(|m| format!("marked `{m}`"));
        }
        if root.is_none() && self.lang == Lang::Java && member && public && kind == "function" && self.accessor(id, name) {
            root = Some("an accessor, which a page or a serializer may call".into());
        }
        if root.is_none() && kind == "function" && (node.is(flag::CONSTRUCTOR) || member && self.owner_name(owner, above) == name) {
            root = Some("called by the language".into());
        }
        if root.is_none() {
            let word = ["override", "partial", "friend", "operator", "extern", "JNIEXPORT", "EMSCRIPTEN_KEEPALIVE", "dllexport", "WINAPI", "CALLBACK", "Q_INVOKABLE"];
            root = (self.lang == Lang::Kotlin).then(|| ["actual", "expect"].into_iter().find(|w| says(w))).flatten().map(|w| format!("written `{w}`"));
            root = root.or_else(|| word.iter().find(|w| says(w) && (**w != "extern" || head.contains("\"C\"")) && (**w != "partial" || kind != "class")).map(|w| format!("written `{w}`")));
            // C++ says it after the parameters.
            if root.is_none() && self.lang == Lang::Cpp && head.trim_end_matches(['{', ' ', '\n']).ends_with("override") {
                root = Some("written `override`".into());
            }
        }
        if root.is_none() && self.lang == Lang::Rust && above != NONE && self.source[self.out.decls[above as usize].span.0 as usize..].starts_with("macro_rules") {
            root = Some("written by a macro".into());
        }
        if root.is_none() && self.lang == Lang::Go && kind == "constant" && self.counted(node.start) {
            root = Some("holds a place in an enumeration".into());
        }
        let kind = if kind == "function" && self.directive(node.start) { "macro" } else { kind };
        if root.is_none() && above != NONE && self.directive(node.start) {
            root = Some("written by a macro".into());
        }
        if root.is_none() && matches!(self.lang, Lang::C | Lang::Cpp) && kind == "function" {
            let led = format!("{} {before}", self.led_by(node.start));
            root = if led.contains("\"C\"") { Some("written `extern`".into()) } else { frames::registers(&led).map(|m| format!("led by `{m}`, which may hand it over")) };
        }
        // `static const bool known = learn();`: the call is the point.
        if root.is_none() && self.lang == Lang::Cpp && kind == "constant" && self.tree.child(id, Role::Value).is_some_and(|v| self.tree.node(v).kind == Kind::Call && self.tree.child(v, Role::Callee).is_some_and(|c| self.tree.node(c).kind == Kind::Function || !frames::pure(self.tree.name(c)) && self.tree.name(c).starts_with(char::is_lowercase))) {
            root = Some("what makes it may do more".into());
        }
        // `template <> struct type_caster<Text>`: a template is asked for, never this answer by its name.
        let special = ["struct ", "class "].iter().any(|w| head.contains(&format!("{w}{name}<"))) || above != NONE && self.out.decls[above as usize].root.as_deref() == Some(SPECIAL);
        if root.is_none() && self.lang == Lang::Cpp && special {
            root = Some(SPECIAL.into());
        }
        // `void IDisposable.Dispose()`: only the interface can call it.
        if root.is_none() && self.lang == Lang::CSharp && place.at == At::Class && owner.is_some() {
            root = Some("answers an interface by its name".into());
        }
        if root.is_none() && !member {
            root = hosts::asks(self.lang, name).map(|who| format!("asked for by {who}, by its name"));
        }
        // `class IsExternalInit` in `System.Runtime.CompilerServices`: the compiler takes it for its own.
        if root.is_none() && self.lang == Lang::CSharp && self.source.contains("namespace System") && self.source.lines().any(|l| l.trim_start().strip_prefix("namespace System").is_some_and(|r| !r.starts_with(text::is_word))) {
            root = Some("stands for a type of the system, which the compiler looks for".into());
        }
        // `$wgServer = 'x';` in LocalSettings.php: whoever includes the file reads it.
        if root.is_none() && self.lang == Lang::Php && kind == "constant" && !member && self.source[node.start as usize..].starts_with('$') {
            root = Some("may be read by what includes its file".into());
        }
        // `void OnFire(InputValue value)`: `On` and the name of an action, set in the editor.
        if root.is_none() && self.lang == Lang::CSharp && kind == "function" && name.starts_with("On") && head.contains("InputValue ") {
            root = Some("a message that Unity sends by its name".into());
        }
        // `static class Extensions`: its methods are called without its name.
        if root.is_none() && self.lang == Lang::CSharp && kind == "class" && says("static") {
            root = Some("holds functions, told one by one".into());
        }
        // `BENCHMARK_DEFINE_F(Group, name)`: a macro that declares.
        if root.is_none() && !name.chars().all(|c| text::is_word(c) || matches!(c, '$' | '#' | '!' | '?' | '=')) {
            root = Some("declared by a macro".into());
        }
        if root.is_none() && self.directive(node.start) && self.source.get(node.end as usize..).is_some_and(|rest| rest.lines().any(|l| l.trim_start().strip_prefix('#').is_some_and(|l| l.trim_start().starts_with("include")))) {
            root = Some("read by a header included after it".into());
        }
        if root.is_none() && self.lang == Lang::Rust && place.at == At::Class && kind != "function" && self.slice(node.start, node.end).contains("#[from]") {
            root = Some("made by a conversion".into());
        }
        if root.is_none() && self.lang == Lang::Rust && above != NONE && kind != "function" && self.out.decls[above as usize].kind == "type" {
            // `#[derive(Deserialize)] enum Kind { Old }`: made from a text.
            let start = self.starts[self.out.decls[above as usize].lines.0 as usize - 1];
            let marks = self.slice(start, node.start).to_owned();
            root = frames::variants(&marks).map(|m| format!("may be made by `{m}`"));
        }
        if root.is_none() && matches!(self.lang, Lang::C | Lang::Cpp) && kind == "function" && name.len() > 2 && !name.contains(|c: char| c.is_lowercase()) {
            root = Some("named by a macro".into());
        }
        if root.is_none() && self.lang == Lang::Rust && self.quoted(node.start) {
            root = Some("written inside a macro".into());
        }
        // `foreach (Item *i, items) { … }`, `inline namespace States { … }`: C has no function in a function.
        if root.is_none() && matches!(self.lang, Lang::C | Lang::Cpp) && kind == "function" && self.tree.child(id, Role::Body).is_some() && (place.at == At::Inside || says("namespace")) {
            root = Some("not a function: a macro or a space read as one".into());
        }
        // A function written in another one is everyone's, once that one has run.
        if root.is_none() && self.lang == Lang::Php && kind == "function" && place.at == At::Inside {
            root = Some("defined for everyone while another function runs".into());
        }
        // `const Register here{…};`, `static Factory factory;`, `Timer t = {30, [] { … }};`: what makes it may do the work.
        if root.is_none() && self.lang == Lang::Cpp && kind == "constant" {
            let at = head.find(name).unwrap_or(0);
            let rest = self.source[(node.start as usize + at + name.len()).min(self.source.len())..].trim_start();
            let led = format!("{} {}", self.led_by(node.start), head.get(..at).unwrap_or(""));
            if rest.starts_with(['{', '(']) || rest.starts_with(';') && place.at != At::Class && frames::makes(&led) || self.slice(node.start, node.end).contains("](") {
                root = Some("what makes it may do more".into());
            }
        }
        if root.is_none() && self.lang == Lang::Ruby && kind == "class" && frames::reopened(&head) {
            root = Some(REOPENED.into());
        }
        if root.is_none() && above != NONE && self.out.decls[above as usize].root.as_deref() == Some(REOPENED) {
            root = Some(REOPENED.into());
        }
        if root.is_none() && self.type_question(id, name, place) {
            root = Some("asks the type checker".into());
        }
        let flags = node.flags;
        if self.lang == Lang::CSharp && flags & flag::ACCESSOR != 0 && !private {
            root = Some("property that a page or a serializer may read".into());
        }
        let path = match (owner, above) {
            (Some(owner), _) => format!("{owner}.{name}"),
            (None, NONE) => name.to_owned(),
            (None, above) => format!("{}.{name}", self.out.decls[above as usize].path),
        };
        let at = node.start as usize + head.find(name).unwrap_or(0);
        self.out.decls.push(Decl {
            name: name.to_owned(),
            path,
            kind,
            span: (node.start, node.end),
            lines: (self.line(node.start), self.line(node.end.max(node.start + 1) - 1)),
            line: self.line(at as u32),
            parent: above,
            reach,
            public,
            member,
            test,
            case,
            root,
            default: node.is(flag::DEFAULT) && script(self.lang),
            // A value of an enumeration of Swift that holds others has no body either.
            promise: (kind == "function" && node.kind == Kind::Function || kind == "class" && matches!(self.lang, Lang::C | Lang::Cpp)) && self.tree.child(id, Role::Body).is_none() || self.asks_for(id, kind, above, &marks),
            bases,
            from,
            effect: false,
            unread: Vec::new(),
            also: Vec::new(),
            cases: Vec::new(),
            preview,
            asks: Vec::new(),
            accessor: node.is(flag::ACCESSOR),
            free: self.tree.child(id, Role::Param).is_none(),
            internal: self.lang == Lang::Kotlin && says("internal") || self.lang == Lang::Swift && !says("public") && !says("open"),
            never: self.never(id),
        });
        index
    }

    /// Written only to ask the type checker: a function that gives its parameter
    /// back under another declared type, an assignment of a name to another
    /// declared type, a cast to another type, `fn _assert_send<T: Send>() {}`.
    /// What it names is read there, and it is not told.
    fn type_question(&self, id: NodeId, name: &str, place: Place) -> bool {
        let cleaned = |node: NodeId| self.slice(self.tree.node(node).start, self.tree.node(node).end).chars().filter(|c| !c.is_whitespace()).collect::<String>();
        match self.tree.node(id).kind {
            Kind::Function if self.lang == Lang::Rust => {
                name.trim_start_matches('_').starts_with("assert")
                    && self.tree.with_role(id, Role::TypeParam).next().is_some()
                    && match self.tree.child(id, Role::Body) {
                        None => true,
                        Some(body) => self.tree.children(body).next().is_none(),
                    }
            }
            Kind::Function if matches!(self.lang, Lang::Python | Lang::TypeScript) => {
                let params: Vec<NodeId> = self.tree.with_role(id, Role::Param).filter(|p| !matches!(self.tree.name(*p), "self" | "cls" | "this")).collect();
                let Some(param) = params.first().filter(|_| params.len() == 1) else { return false };
                let (Some(ptype), Some(rtype)) = (self.tree.child(*param, Role::Type), self.tree.child(id, Role::Type)) else { return false };
                if cleaned(ptype).is_empty() || cleaned(ptype) == cleaned(rtype) {
                    return false;
                }
                let Some(body) = self.tree.child(id, Role::Body) else { return false };
                let statements: Vec<NodeId> = if self.tree.node(body).kind == Kind::Block { self.tree.children(body).collect() } else { vec![body] };
                statements.len() == 1
                    && self.tree.node(statements[0]).kind == Kind::Return
                    && self.tree.child(statements[0], Role::Value).is_some_and(|v| self.tree.node(v).kind == Kind::Name && self.tree.name(v) == self.tree.name(*param))
            }
            Kind::Let | Kind::Assign if place.at == At::Top && (name == "_" || name.starts_with('_')) => {
                let Some(value) = self.tree.child(id, Role::Value) else { return false };
                if self.lang == Lang::Python {
                    self.tree.child(id, Role::Type).is_some_and(|ann| self.tree.node(value).kind == Kind::Name && cleaned(ann) != cleaned(value))
                } else if self.lang == Lang::TypeScript {
                    let ann = self.tree.child(id, Role::Type).map(|t| cleaned(t));
                    self.tree.subtree(value).any(|n| {
                        self.tree.node(n).kind == Kind::Cast
                            && !self.within_function(value, n)
                            && self.tree.child(n, Role::Type).is_some_and(|t| ann.as_deref() != Some(cleaned(t).as_str()))
                    })
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// `class Own(Protocol): def total(self): ...`, `@abstractmethod`: what others have to write.
    fn asks_for(&self, id: NodeId, kind: &str, above: u32, marks: &[(String, NodeId)]) -> bool {
        if self.lang != Lang::Python || kind != "function" || above == NONE || self.out.decls[above as usize].kind != "class" {
            return false;
        }
        let body = self.tree.child(id, Role::Body).map_or("", |b| self.slice(self.tree.node(b).start, self.tree.node(b).end));
        marks.iter().any(|m| m.0.rsplit('.').next().is_some_and(|l| l.starts_with("abstract"))) || body.trim_end().ends_with("...") || body.trim_end().rsplit('\n').next().is_some_and(|l| l.trim_start().starts_with("raise NotImplementedError"))
    }

    /// `it('halves', () => { … })`: a test that has no name of its own.
    fn case(&mut self, id: NodeId, told: String, place: Place) -> u32 {
        let node = *self.tree.node(id);
        let line = self.line(node.start);
        self.out.decls.push(Decl {
            name: told.clone(),
            path: told,
            kind: "test",
            span: (node.start, node.end),
            lines: (line, self.line(node.end - 1)),
            line,
            parent: place.decl,
            reach: Reach::File,
            public: false,
            member: false,
            test: true,
            case: true,
            root: Some("a test".into()),
            default: false,
            promise: false,
            bases: Vec::new(),
            from: Vec::new(),
            effect: false,
            unread: Vec::new(),
            also: Vec::new(),
            cases: Vec::new(),
            preview: false,
            asks: Vec::new(),
            accessor: false,
            free: true,
            internal: false,
            never: false,
        });
        self.out.decls.len() as u32 - 1
    }

    /// `class Cart : Shown by other { fun add() … }`: the tree takes the body of
    /// the class for one of its constructor.
    fn constructs(&self, decl: u32) -> bool {
        self.out.decls.get(decl as usize).is_some_and(|d| d.parent != NONE && self.out.decls[d.parent as usize].name == d.name)
    }

    /// What stands between the declaration before and this one, comments left
    /// out: `HOOK("update")` on the line above, `extern "C"`.
    fn led_by(&self, at: u32) -> String {
        let before = self.source.get(..at as usize).unwrap_or("");
        let before = &before[before.rfind([';', '}', '{']).map_or(0, |n| n + 1)..];
        let mut lines: Vec<&str> = before.rsplit('\n').take(4).enumerate().take_while(|(i, l)| *i == 0 || !l.trim().is_empty()).map(|(_, l)| l).collect();
        lines.retain(|l| !["//", "/*", "*", "#"].iter().any(|m| l.trim_start().starts_with(m)));
        lines.reverse();
        lines.join(" ")
    }

    /// Where the property of this `get()` begins: `private val total: Int get() = 1`.
    fn property(&self, at: u32, name: &str) -> u32 {
        let from = self.source.floor_char_boundary((at as usize).saturating_sub(4000));
        let before = self.source.get(from..at as usize).unwrap_or("");
        let whole = |i: usize| !before[..i].ends_with(text::is_word) && !before[i + name.len()..].starts_with(text::is_word);
        let named = before.rmatch_indices(name).filter(|(i, _)| whole(*i)).map(|(i, _)| (from + i) as u32);
        let mut declared = named.filter(|i| text::words(self.front(*i)).any(|(_, w)| matches!(w, "val" | "var")));
        declared.next().map_or(at, |i| i - self.front(i).trim_start().len() as u32)
    }

    /// Inside the braces of a macro that writes code: `macro_rules! m { … }`, `quote! { … }`.
    fn quoted(&self, at: u32) -> bool {
        let before = &self.source[..at as usize];
        ["macro_rules!", "quote!", "quote_spanned!"].iter().filter_map(|m| before.rfind(m)).any(|from| {
            let depth = before[from..].bytes().fold((0, false), |(open, seen), b| match b {
                b'{' | b'(' => (open + 1, true),
                b'}' | b')' if seen && open <= 1 => (i32::MIN / 2, true),
                b'}' | b')' => (open - 1, seen),
                _ => (open, seen),
            });
            // What stands in the name's own brace is a rule, not the macro itself.
            depth.0 > 0
        })
    }

    /// What the line says before this place.
    fn front(&self, at: u32) -> &str {
        let before = self.source.get(..at as usize).unwrap_or("");
        &before[before.rfind([';', '\n', '}', '{']).map_or(0, |n| n + 1)..]
    }

    /// The marks of a declaration of Kotlin, which the tree loses when they
    /// have arguments and stand on lines of their own.
    fn marks_above(&self, at: u32, before: &str) -> Vec<String> {
        let above = self.source.get(..at as usize).unwrap_or("");
        let own = above.rfind('\n').map_or(0, |n| n + 1);
        let mut lines: Vec<&str> = Vec::new();
        // Closed and not yet opened, from the bottom up.
        let mut depth = 0i32;
        for line in above[..own].lines().rev().take(20) {
            let open = depth;
            depth += line.matches(')').count() as i32 - line.matches('(').count() as i32;
            let mark = line.trim_start().starts_with('@') && !["fun ", "val ", "var ", "class "].iter().any(|w| line.contains(w));
            if !(mark && depth == 0 || open + depth > 0 && !mark) {
                break;
            }
            lines.push(line);
        }
        let marks = lines.into_iter().chain([&above[own..], before]).map(str::trim_start).filter(|l| l.starts_with('@'));
        marks.flat_map(|l| l.split('@').skip(1)).map(|m| m.split(|c: char| !text::is_word(c) && c != '.' && c != ':').next().unwrap_or("").to_owned()).collect()
    }

    /// `getTotal() { return total; }`
    fn accessor(&self, id: NodeId, name: &str) -> bool {
        let params = self.tree.with_role(id, Role::Param).count();
        let of = |p: &str| name.strip_prefix(p).is_some_and(|r| r.starts_with(char::is_uppercase));
        (params == 0 && (of("get") || of("is")) || params == 1 && of("set")) && self.tree.child(id, Role::Body).is_some_and(|b| self.tree.children(b).count() < 2)
    }

    /// Name of the class a method belongs to.
    fn owner_name<'s>(&'s self, owner: Option<&'s str>, above: u32) -> &'s str {
        match owner {
            Some(owner) => owner.rsplit('.').next().unwrap_or(owner),
            None if above == NONE => "",
            None => &self.out.decls[above as usize].name,
        }
    }

    /// Names bound anywhere in a function, its inner functions left out.
    fn scope(&mut self, function: NodeId, place: Place) -> Scope {
        const WHOLE: (u32, u32) = (0, u32::MAX);
        let mut scope = Scope::default();
        // Names this function gives to another scope: `global PRED`, `nonlocal pred`.
        // They are read first: an assignment to one is no declaration of its own.
        let mut free: HashSet<String> = HashSet::new();
        let mut waiting: Vec<NodeId> = self.tree.children(function).collect();
        while let Some(id) = waiting.pop() {
            match self.tree.node(id).kind {
                Kind::ScopeDecl => free.extend(self.tree.children(id).map(|c| self.tree.name(c).to_owned())),
                Kind::Function | Kind::Class => {}
                _ => waiting.extend(self.tree.children(id)),
            }
        }
        let inside = Place { at: At::Inside, ..place };
        // A variable of these belongs to the whole function, of others to its block.
        let wide = hash(self.lang) || self.lang == Lang::Php;
        // Parameters come last: they are read first.
        let mut stack: Vec<(NodeId, (u32, u32))> = self.tree.children(function).map(|c| (c, WHOLE)).collect();
        stack.sort_by_key(|(c, _)| self.tree.node(*c).kind == Kind::Param);
        while let Some((id, around)) = stack.pop() {
            let node = *self.tree.node(id);
            let mut bound = Vec::new();
            let block = match node.kind {
                Kind::Comp => (node.start, node.end),
                Kind::Block | Kind::If | Kind::Loop | Kind::Case | Kind::Catch if !wide => (node.start, node.end),
                _ => around,
            };
            match node.kind {
                Kind::Decorator => continue,
                Kind::Param => {
                    if node.sym != sci_uast::NONE {
                        scope.add(self.bare(self.tree.name(id).trim_start_matches(['*', '&'])), (0, u32::MAX, NONE));
                    }
                    for pattern in self.tree.with_role(id, Role::Pattern) {
                        self.targets(pattern, &mut bound);
                    }
                    for name in bound {
                        scope.add(self.bare(self.tree.name(name)), (0, u32::MAX, NONE));
                    }
                    continue;
                }
                Kind::Function => {
                    let name = self.tree.name(id).to_owned();
                    // A declaration of C++ inside a function is a variable more often than not.
                    if !name.is_empty() && !free.contains(name.as_str()) && !node.is(flag::LAMBDA) && node.role != Role::Value && self.tree.child(id, Role::Body).is_some() && scope.at(&name, node.start).is_none() {
                        let decl = self.declare(id, &name, "function", inside);
                        scope.add(&name, (around.0, around.1, decl));
                    }
                    continue;
                }
                Kind::Class => {
                    let name = self.tree.name(id).to_owned();
                    if !name.is_empty() {
                        scope.add(&name, (around.0, around.1, NONE));
                    }
                    continue;
                }
                Kind::ScopeDecl => free.extend(self.tree.children(id).map(|c| self.tree.name(c).to_owned())),
                Kind::Import => {
                    for name in self.tree.children(id) {
                        let local = self.tree.child(name, Role::Target).unwrap_or(name);
                        // Bound here, but it names something of another file.
                        self.import(id, name);
                        free.insert(self.tree.name(local).to_owned());
                    }
                    continue;
                }
                Kind::Let | Kind::Assign => {
                    let value = self.tree.child(id, Role::Value);
                    let targets: Vec<_> = self.tree.with_role(id, Role::Target).collect();
                    for target in &targets {
                        self.targets(*target, &mut bound);
                    }
                    // Elsewhere `x = 1` changes a variable that exists.
                    if node.kind == Kind::Assign && !wide {
                        bound.clear();
                    }
                    // `x ??= () => 1` gives a value to a name that exists.
                    let new = node.op == Op::None && (node.kind == Kind::Let || hash(self.lang));
                    let lambda = new && value.is_some_and(|v| self.tree.node(v).kind == Kind::Function);
                    if lambda && bound.len() == 1 && targets.len() == 1 && self.tree.node(targets[0]).kind == Kind::Name && !free.contains(self.tree.name(bound[0])) && scope.at(self.tree.name(bound[0]), node.start).is_none() {
                        let name = self.tree.name(bound[0]).to_owned();
                        let decl = self.declare(id, &name, "function", inside);
                        scope.add(&name, (around.0, around.1, decl));
                        continue;
                    }
                    // A Rust pattern name that is a constant, a static or a unit struct binds nothing.
                    if node.kind == Kind::Let && self.lang == Lang::Rust {
                        bound.retain(|n| !self.held.contains(self.tree.name(*n)));
                    }
                }
                Kind::Loop | Kind::Catch | Kind::Item | Kind::Clause => {
                    for target in self.tree.with_role(id, Role::Target) {
                        self.targets(target, &mut bound);
                    }
                    if node.kind == Kind::Loop && self.lang == Lang::Rust {
                        bound.retain(|n| !self.held.contains(self.tree.name(*n)));
                    }
                }
                Kind::Case => {
                    for pattern in self.tree.with_role(id, Role::Pattern) {
                        self.targets(pattern, &mut bound);
                    }
                    // `None`, `LIMIT`: constants, not new names. In Python
                    // every bare name in a pattern captures.
                    bound.retain(|n| (self.lang == Lang::Python || self.tree.name(*n).starts_with(|c: char| c.is_lowercase() || c == '_')) && !self.held.contains(self.tree.name(*n)));
                }
                _ => {}
            }
            for name in bound {
                // `let config = config();` names the function before it hides it.
                let hold = match node.kind {
                    Kind::Let | Kind::Assign if !wide => (node.end, block.1, NONE),
                    Kind::Clause => (around.0, around.1, NONE),
                    _ if wide => (0, u32::MAX, NONE),
                    _ => (self.tree.node(name).end, block.1, NONE),
                };
                scope.add(self.bare(self.tree.name(name)), hold);
            }
            stack.extend(self.tree.children(id).map(|c| (c, block)));
        }
        for name in free {
            scope.names.remove(&name);
        }
        scope
    }

    fn import(&mut self, import: NodeId, name: NodeId) {
        let module = self.tree.name(import).to_owned();
        let original = self.tree.name(name).to_owned();
        let local = self.tree.child(name, Role::Target).map_or_else(|| original.clone(), |t| self.tree.name(t).to_owned());
        // `a as b` of an import or a re-export: what uses `b` uses `a`.
        if local != original && !original.is_empty() && !matches!(original.as_str(), "*" | "default") {
            let pair = (local.clone(), original.clone());
            if !self.out.renamed.contains(&pair) {
                self.out.renamed.push(pair);
            }
        }
        self.imports.insert(local, (original, module));
    }

    /// A name that stands for a value: whose is it?
    fn name(&mut self, word: &str, at: u32, place: Place, called: bool) {
        let bare = self.bare(word);
        for scope in self.scopes.iter().rev() {
            if let Some(decl) = scope.at(bare, at) {
                if decl != NONE {
                    return self.emit(bare, How::Own(decl), place, called);
                }
                // In these a function and a variable may share a name. In Ruby
                // only the bare word may be the variable: `f(x)` is the method.
                if !(called && (self.lang == Lang::Php || stated(self.lang) || self.lang == Lang::Ruby)) {
                    return;
                }
            }
        }
        self.named.insert(bare.to_owned());
        if binds(self.lang) && self.modular {
            if self.top.contains(bare) {
                self.emit(bare, How::Here, place, called);
                // `try: from a import f` and, failing that, `f = None`.
                if !self.imports.contains_key(bare) {
                    return;
                }
            }
            if let Some((original, module)) = self.imports.get(bare).cloned() {
                let key = module_key(&module);
                match original.as_str() {
                    "default" => return self.emit(&key, How::Default, place, called),
                    "*" | "" => return self.emit(&key, How::All, place, called),
                    _ => {
                        // `from a import b`: a name of `a`, or a module `b`.
                        self.emit(&original, How::Bare, place, called);
                        if self.lang == Lang::Python {
                            self.emit(&original, How::Module, place, called);
                            if !called {
                                self.emit(&original, How::All, place, called);
                            }
                        }
                        return;
                    }
                }
            }
        } else if let Some((original, _)) = self.imports.get(bare).cloned() {
            if original != bare && original != "*" && !original.is_empty() {
                self.emit(&original, How::Bare, place, called);
            }
        }
        self.emit(bare, How::Bare, place, called);
    }

    /// A string: a word alone may be a name looked up at run time, a sentence is not.
    fn string(&mut self, written: &str, place: Place) {
        let inner = written.trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim_matches(['"', '\'', '`', ':']);
        let source = if inner.is_empty() { written } else { inner };
        let sentence = source.trim().contains(char::is_whitespace);
        let code = [".ts", ".js", ".mjs", ".cjs", ".tsx", ".jsx", ".py", ".rb", ".php", ".cs", ".lua"].iter().any(|e| source.ends_with(e));
        if code && !sentence && !source.contains(['*', '{']) {
            self.emit(source.trim_start_matches(['.', '/']), How::Path, place, false);
        }
        // `...Rows` in a document of GraphQL.
        let spread = script(self.lang) && sentence;
        for after in source.split("...").skip(1).filter(|_| spread) {
            if let Some((_, word)) = text::words(after).next().filter(|w| w.0 == 0) {
                self.emit(word, How::Text, place, false);
            }
        }
        let holes = without_holes(source);
        let found: Vec<(usize, String)> = text::words(&holes).map(|(at, w)| (at, w.to_owned())).collect();
        for (at, word) in found {
            let called = holes.as_bytes().get(at + word.len()) == Some(&b'(');
            if !sentence || called || text::compound(&word) {
                self.emit(&word, How::Text, place, false);
            }
        }
        // `./plugins/*.js`, `` `./plugins/${name}` ``, `app.plugins.{name}`
        let hole = source.find(['*', '{']).map(|at| at - usize::from(at > 0 && matches!(source.as_bytes()[at - 1], b'$' | b'#')));
        if let Some(hole) = hole.filter(|_| !sentence && source.len() < 200) {
            // A pattern in a list of settings opens nothing by itself.
            let star = source[hole..].starts_with('*');
            if !star || source.starts_with('.') && self.out.place().is_none() {
                self.folder(&source[..hole], star, place);
            }
        }
    }

    /// Modules opened by a path whose end is made at run time.
    fn folder(&mut self, path: &str, star: bool, place: Place) {
        let slash = path.contains('/');
        let local = path.starts_with('.') || path.starts_with("@/") || path.starts_with("~/") || star && slash || self.lang == Lang::Python && !slash && path.contains('.');
        let Some(end) = path.rfind(if slash { '/' } else { '.' }).filter(|_| local) else { return };
        let written = &path[..end];
        let folder = if slash && path.starts_with('.') {
            // From the folder of this file: `/src/pages`.
            let mut parts: Vec<&str> = text::folder(&self.out.path).split('/').filter(|p| !p.is_empty()).collect();
            for part in written.split('/') {
                match part {
                    "." | "" => {}
                    ".." => drop(parts.pop()),
                    _ => parts.push(part),
                }
            }
            format!("/{}", parts.join("/"))
        } else {
            let part = |p: &&str| !p.is_empty() && !matches!(*p, "@" | "~" | ".");
            written.split(['/', '.']).filter(part).collect::<Vec<_>>().join("/")
        };
        self.emit(&folder, How::Folder, place, false);
    }

    fn visit(&mut self, id: NodeId, place: Place) {
        let node = *self.tree.node(id);
        let called = node.role == Role::Callee;
        // `#Preview { Card() }`: a tool shows it, the program does not.
        let shown = self.lang == Lang::Swift && node.kind == Kind::Call && place.at == At::Top && self.tree.child(id, Role::Callee).is_some_and(|c| self.tree.name(c) == "Preview");
        if shown {
            self.out.previews.push((node.start, node.end));
        }
        let place = Place { test: place.test || shown, ..place };
        // `#[cfg(feature = "x")]` declares nothing.
        let place = if node.role == Role::Decorator { Place { at: At::Inside, ..place } } else { place };
        if node.role == Role::Decorator && self.lang == Lang::CSharp {
            // `[Route]` is `RouteAttribute`.
            let name = format!("{}Attribute", self.tree.name(id).rsplit('.').next().unwrap_or(""));
            self.emit(&name, How::Bare, place, false);
        }
        match node.kind {
            Kind::Function => return self.function(id, place),
            Kind::Class => return self.class(id, place),
            Kind::Let | Kind::Assign => return self.binding(id, place),
            Kind::Import => {
                let module = self.tree.name(id).to_owned();
                let key = module_key(&module);
                let module_of = module.clone();
                self.out.modules.push(module);
                self.emit(&key, How::Module, place, false);
                let again = script(self.lang) && self.slice(node.start, node.start + 6) == "export";
                let mut names = 0;
                let star = self.tree.children(id).next().is_none_or(|n| self.tree.name(n) == "*" && self.tree.child(n, Role::Target).is_none());
                if star && (again || self.lang == Lang::Python && self.slice(node.start, node.end).trim_end().ends_with('*')) {
                    self.out.stars.push(key.clone());
                }
                for name in self.tree.children(id).collect::<Vec<_>>() {
                    names += 1;
                    self.import(id, name);
                    let original = self.tree.name(name).to_owned();
                    if original == "*" && matches!(self.lang, Lang::Java | Lang::Kotlin) {
                        self.classes(&module_of, place);
                    }
                    if again || self.lang == Lang::Rust && self.slice(node.start, node.start + 4) == "pub " {
                        self.again(&original, self.line(self.tree.node(name).start), place);
                        if original == "default" {
                            self.emit(&key, How::Again, place, false);
                        }
                        let local = self.tree.child(name, Role::Target).map_or(original, |t| self.tree.name(t).to_owned());
                        self.named.insert(local);
                    } else if self.lang == Lang::Python {
                        self.emit(&original, How::Module, place, false);
                    }
                }
                // `import('./page')` handed to a loader, which takes the default, and `require('./page').default`.
                if names == 0 && script(self.lang) && matches!(node.role, Role::Value | Role::Arg | Role::Object) {
                    self.emit(&key, How::Default, place, false);
                }
                return;
            }
            Kind::ScopeDecl if script(self.lang) && place.at == At::Top => {
                let line = self.line(node.start);
                for inner in self.tree.subtree(id).skip(1) {
                    // `export { a as b }`: `b` is the name other files import.
                    if self.tree.node(inner).kind == Kind::Entry {
                        if let Some(value) = self.tree.child(inner, Role::Value) {
                            let (alias, original) = (self.tree.name(inner).to_owned(), self.tree.name(value).to_owned());
                            if !alias.is_empty() && alias != original {
                                let pair = (alias, original);
                                if !self.out.renamed.contains(&pair) {
                                    self.out.renamed.push(pair);
                                }
                            }
                        }
                    }
                    if self.tree.node(inner).kind == Kind::Name {
                        let name = self.tree.name(inner).to_owned();
                        self.named.insert(name.clone());
                        self.again(&name, line, place);
                    }
                }
                return;
            }
            Kind::Name => {
                let name = self.tree.name(id).to_owned();
                // Straight in the body of a class, a name is one of its members too.
                if place.at == At::Class {
                    self.emit(&name, How::Member, place, called);
                }
                self.name(&name, node.start, place, called);
                self.accessors(&name, place);
            }
            Kind::Member => {
                let name = self.bare(self.tree.name(id)).to_owned();
                let object_node = self.tree.child(id, Role::Object);
                let object = object_node.map(|o| self.tree.name(o).to_owned());
                // `self.x`, `this.x`, `$this->x` and `Self::x` name a member of the class around them.
                let own = object.as_deref().is_some_and(|o| o == "Self" || matches!(self.bare(o), "self" | "this")) || object_node.is_some_and(|o| self.tree.node(o).kind == Kind::This);
                let holder = own.then(|| self.home(place)).flatten();
                // A receiver made in place, or a variable of known type, holds only that type.
                let known = object_node.and_then(|o| {
                    if self.tree.node(o).kind == Kind::Call {
                        made_type(self.tree, self.source, o)
                    } else if object.as_deref().is_some_and(|v| !v.contains(['.', ':'])) {
                        typed_at(&self.typed, self.bare(object.as_deref().unwrap_or("")), self.tree.node(o).start)
                    } else {
                        None
                    }
                });
                // What stands before it, unless it is a value or a name
                // imported under another: those say nothing about the type.
                let via = match (&holder, &known) {
                    (Some(h), _) => h.clone(),
                    (_, Some(t)) => t.clone(),
                    _ => match &object {
                        Some(o) if !o.is_empty() => {
                            let single = !o.contains(['.', ':']);
                            let aliased = single && self.imports.get(o.as_str()).is_some_and(|(orig, _)| orig.as_str() != o.as_str() && orig.as_str() != "*" && !orig.is_empty());
                            let bound = single && self.tree.child(id, Role::Object).is_some_and(|node| {
                                let at = self.tree.node(node);
                                self.scopes.iter().any(|s| s.at(o, at.start).is_some())
                            });
                            if aliased || bound { String::new() } else { o.clone() }
                        }
                        _ => String::new(),
                    },
                };
                self.emit_via(&name, How::Member, place, called, &via, holder.is_some());
                if self.lang == Lang::Kotlin {
                    // `::total`, and `cart.total()` where `fun Cart.total()` stands in the function around it.
                    if object.is_none() && node.is(flag::LAMBDA) {
                        self.name(&name, node.start, place, true);
                    } else if let Some(decl) = self.scopes.iter().rev().find_map(|s| s.at(&name, node.start).filter(|d| *d != NONE)) {
                        self.emit(&name, How::Own(decl), place, called);
                    }
                }
                self.accessors(&name, place);
                if matches!(object.as_deref(), Some("window" | "globalThis" | "exports" | "global")) {
                    self.emit(&name, How::Here, place, called);
                }
                // `module.name` does not take all of the module.
                if let Some(object) = self.tree.child(id, Role::Object) {
                    let at = self.tree.node(object);
                    let local = self.tree.name(object).to_owned();
                    let bound = self.scopes.iter().any(|s| s.at(&local, at.start).is_some());
                    if at.kind == Kind::Name && !bound && !self.top.contains(&local) {
                        if let Some((original, module)) = self.imports.get(&local).cloned() {
                            self.named.insert(local);
                            let key = module_key(&module);
                            match original.as_str() {
                                "default" => self.emit(&key, How::Default, place, false),
                                "*" | "" => self.emit(&key, How::Module, place, false),
                                _ => {
                                    self.emit(&original, How::Bare, place, false);
                                    self.emit(&original, How::Module, place, false);
                                }
                            }
                            for child in self.tree.children(id).skip(1).collect::<Vec<_>>() {
                                self.visit(child, place);
                            }
                            return;
                        }
                    }
                }
            }
            Kind::Type => {
                let written = self.tree.name(id).to_owned();
                for (at, word) in text::words(&written) {
                    // `Cart?`, `Cart!`: a type that may be missing.
                    let word = if self.lang == Lang::Ruby { word } else { word.trim_end_matches(['?', '!']) };
                    // After a `.` or `::` the word is this type's, not any of its name.
                    if !written[..at].trim_end().ends_with(['.', ':']) {
                        self.name(word, u32::MAX, place, false);
                    }
                    if written.contains(['.', ':']) {
                        let before = written[..at].trim_end_matches(['.', ':']);
                        let mut start = 0;
                        for (i, c) in before.char_indices() {
                            if !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':')) {
                                start = i + c.len_utf8();
                            }
                        }
                        self.emit_via(word, How::Member, place, false, &before[start..], false);
                    }
                }
            }
            Kind::NamedArg | Kind::Entry => {
                let key = self.tree.name(id).to_owned();
                self.lend(self.tree.child(id, Role::Value), &key);
                self.emit(&key, How::Member, place, false);
                // Read in a macro as something else than it is.
                if !key.chars().all(text::is_word) {
                    for (_, word) in text::words(&key) {
                        self.emit(word, How::Text, place, false);
                    }
                }
            }
            Kind::Literal if matches!(node.op, Op::Str | Op::Symbol | Op::Bytes) => {
                // The text that describes a function stands alone in its body.
                let alone = node.role == Role::Child && self.lang == Lang::Python && node.op == Op::Str;
                let described = alone && !matches!(self.source.as_bytes().get(node.end as usize), Some(b',' | b')' | b']' | b'}'));
                let written = self.tree.name(id).to_owned();
                if described && written.contains(['\n', ' ']) {
                    let line = self.line(node.start);
                    self.note(&written, line);
                } else {
                    self.string(&written, place);
                }
            }
            Kind::Template => {
                let written = self.tree.name(id).to_owned();
                self.string(&written, place);
                self.made(&written);
            }
            Kind::Binary if matches!(node.op, Op::Add | Op::Concat | Op::Mod) => {
                for (role, end) in [(Role::Left, false), (Role::Right, true)] {
                    if let Some(part) = self.tree.child(id, role).filter(|p| self.tree.node(*p).op == Op::Str) {
                        let written = self.tree.name(part).trim_matches(['"', '\'']).to_owned();
                        self.piece(&written, end);
                        // `"&impl_" + kind + "_" + name`, in a script that writes code.
                        self.piece(written.rsplit(|c| !text::is_word(c)).next().unwrap_or(""), false);
                        if !end && written.ends_with(['/', '.']) {
                            self.folder(&written, false, place);
                        }
                    }
                }
            }
            Kind::Call => {
                self.hand(id);
                self.effect(id, place);
                if place.test && script(self.lang) {
                    if let Some(told) = crate::suites::call(self.tree, id) {
                        let decl = self.case(id, told, place);
                        for child in self.tree.children(id).collect::<Vec<_>>() {
                            self.visit(child, Place { decl, ..place });
                        }
                        return;
                    }
                }
            }
            // `await main()`
            Kind::Unary if place.at == At::Top && node.role == Role::Child => self.out.quiet = false,
            Kind::Unread | Kind::Opaque => {
                let written = self.slice(node.start, node.end).to_owned();
                for (_, word) in text::words(&written) {
                    self.emit(word, How::Text, place, false);
                }
            }
            _ => {}
        }
        for child in self.tree.children(id).collect::<Vec<_>>() {
            self.visit(child, place);
        }
    }

    /// `cart.total` of Kotlin calls `getTotal()` of Java, and the other way round.
    fn accessors(&mut self, name: &str, place: Place) {
        if !matches!(self.lang, Lang::Java | Lang::Kotlin) {
            return;
        }
        if let Some(rest) = ["get", "set", "is"].iter().find_map(|p| name.strip_prefix(p)).filter(|r| r.starts_with(char::is_uppercase)) {
            let lower = rest[..1].to_ascii_lowercase() + &rest[1..];
            self.emit(&lower, How::Member, place, false);
        } else if self.lang == Lang::Kotlin && name.starts_with(|c: char| c.is_ascii_lowercase()) {
            let upper = name[..1].to_ascii_uppercase() + &name[1..];
            for part in ["get", "set", "is"] {
                self.emit(&format!("{part}{upper}"), How::Member, place, false);
            }
        }
    }

    fn effect(&mut self, id: NodeId, place: Place) {
        let node = self.tree.node(id);
        if place.at == At::Top && matches!(node.role, Role::Child) {
            self.out.quiet = false;
        }
        let callee = self.tree.child(id, Role::Callee).map_or("", |c| self.tree.name(c));
        if ["glob", "Glob", "context", "importAll"].iter().any(|w| callee.contains(w)) {
            let patterns: Vec<String> = self.tree.subtree(id).filter(|n| self.tree.node(*n).op == Op::Str).map(|n| self.tree.name(n).trim_matches(['"', '\'', '`']).to_owned()).collect();
            for pattern in patterns.iter().filter(|p| !p.starts_with('.')) {
                if let Some(star) = pattern.find('*') {
                    self.folder(&pattern[..star], true, place);
                }
            }
        }
        // `getattr(self, name)`: any method of this class may be the one.
        let looks = frames::looks_up(self.lang, callee);
        if looks {
            let args: Vec<_> = self.tree.with_role(id, Role::Arg).collect();
            let known = |a: &NodeId| self.tree.node(*a).kind == Kind::Literal;
            let first = args.first().map(|a| self.tree.name(*a)).unwrap_or("");
            let own = matches!(first, "self" | "cls" | "this") || args.first().is_some_and(|a| self.tree.node(*a).kind == Kind::This) || self.lang == Lang::Ruby;
            if own && !args.is_empty() && !args.iter().skip(usize::from(self.lang != Lang::Ruby)).any(known) {
                let mut class = place.decl;
                while class != NONE && self.out.decls[class as usize].kind != "class" {
                    class = self.out.decls[class as usize].parent;
                }
                if class != NONE {
                    let name = self.out.decls[class as usize].name.clone();
                    self.out.made.push((format!("{name}."), true));
                }
            }
        }
    }

    fn again(&mut self, name: &str, line: u32, place: Place) {
        self.out.again.entry(name.to_owned()).or_insert(line);
        self.emit(name, How::Again, place, false);
    }

    fn note(&mut self, text: &str, line: u32) {
        for (at, word) in text::words(text) {
            if word.len() > 2 {
                let line = line + text[..at].bytes().filter(|b| *b == b'\n').count() as u32;
                self.out.noted.entry(word.to_owned()).or_insert(line);
            }
        }
    }

    /// The fixed beginning and end of a name with a hole.
    fn made(&mut self, written: &str) {
        let inner = written.trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim_matches(['"', '\'', '`', ':']);
        let Some(first) = inner.find('{') else { return };
        self.piece(inner[..first].trim_end_matches(['$', '#']).rsplit(|c| !text::is_word(c)).next().unwrap_or(""), false);
        if let Some(last) = inner.rfind('}') {
            self.piece(&inner[last + 1..], true);
        }
    }

    /// `serve(address, Handler)`: a library is given a class, and calls its methods.
    fn hand(&mut self, id: NodeId) {
        let Some(callee) = self.tree.child(id, Role::Callee).filter(|_| script(self.lang) || matches!(self.lang, Lang::Python | Lang::Go)) else { return };
        let mut first = callee;
        while let Some(object) = self.tree.child(first, Role::Object) {
            first = object;
        }
        let owner = self.tree.name(first);
        let last = |m: &&String| called(m, owner);
        let module = self.imports.get(owner).map(|i| i.1.clone()).or_else(|| match self.lang {
            Lang::Go => self.out.modules.iter().find(last).cloned(),
            // `import uvicorn` gives no other name.
            Lang::Python if !owner.is_empty() && self.imports_whole(owner) => Some(owner.to_owned()),
            _ => None,
        });
        // `model.add_wrapper(key, Weight(…))`: nothing here says what `model` is.
        if module.is_none() && self.lang != Lang::Go && self.tree.child(callee, Role::Object).is_some() && !frames::holds(self.tree.name(callee)) {
            for arg in self.tree.with_role(id, Role::Arg).collect::<Vec<_>>() {
                let made = self.tree.child(arg, Role::Callee).filter(|_| self.tree.node(arg).kind == Kind::Call).map(|c| self.tree.name(c).to_owned());
                self.out.handed.extend(made.filter(|m| m.starts_with(char::is_uppercase)).map(|m| (m, format!("?{}", self.tree.name(callee)))));
            }
        }
        let Some(module) = module.filter(|m| !frames::asks_only(self.tree.name(callee)) && !(self.lang == Lang::Go && frames::go_standard(m))) else { return };
        let keeps = frames::keeps(self.tree.name(callee));
        for arg in self.tree.with_role(id, Role::Arg).collect::<Vec<_>>() {
            self.given(arg, &module);
            // `collector = Collector()`, then `REGISTRY.register(collector)`.
            if keeps && self.tree.node(arg).kind == Kind::Name {
                let name = self.tree.name(arg);
                let made = text::words(self.source).filter(|(_, w)| *w == name).find_map(|(at, w)| {
                    let value = self.source[at + w.len()..].trim_start().strip_prefix('=')?.trim_start();
                    let class = text::words(value.strip_prefix("new ").unwrap_or(value)).next()?.1;
                    class.starts_with(char::is_uppercase).then(|| class.to_owned())
                });
                self.out.handed.extend(made.map(|class| (class, module.clone())));
            }
        }
    }

    /// `@implementer(ITransport) class Wrapper`: what gives the mark knows what it asks for.
    fn marked(&mut self, id: NodeId, name: &str) {
        for mark in self.tree.with_role(id, Role::Decorator).collect::<Vec<_>>() {
            let word = self.tree.name(mark).to_owned();
            let first = word.split('.').next().unwrap_or("").to_owned();
            let node = self.tree.node(mark);
            let asks = self.slice(node.start, node.end).split_once('(').is_some_and(|(_, args)| text::words(args).any(|(_, w)| w.starts_with(char::is_uppercase) && w.len() > 1 && !matches!(w, "True" | "False" | "None")));
            if let Some((_, module)) = self.imports.get(&first).cloned().filter(|_| asks) {
                self.out.handed.push((name.to_owned(), module));
            }
        }
    }

    fn imports_whole(&self, name: &str) -> bool {
        self.out.modules.iter().any(|m| m.split('.').next() == Some(name))
    }

    /// The classes named in what a module receives.
    fn given(&mut self, value: NodeId, module: &str) {
        if self.tree.node(value).kind == Kind::Function {
            return;
        }
        for part in self.tree.subtree(value).filter(|p| matches!(self.tree.node(*p).kind, Kind::Name | Kind::Type)).take(40) {
            let name = self.tree.name(part);
            if name.starts_with(char::is_uppercase) || self.lang == Lang::Go {
                self.out.handed.push((name.to_owned(), module.to_owned()));
            }
        }
    }

    fn piece(&mut self, piece: &str, end: bool) {
        if piece.len() >= 3 && piece.chars().all(text::is_word) {
            self.out.made.push((piece.to_owned(), end));
        }
    }

    fn function(&mut self, id: NodeId, place: Place) {
        let node = *self.tree.node(id);
        let name = self.tree.name(id).to_owned();
        let known = self.nodes.get(&id).copied();
        let mut inner = place;
        if let Some(decl) = known {
            inner.decl = decl;
        } else if !name.is_empty() && !node.is(flag::LAMBDA) && place.at != At::Inside && node.role != Role::Value && !self.handed_over(id) {
            inner.decl = self.declare(id, &name, "function", place);
        }
        if inner.decl != NONE {
            inner.test |= self.out.decls[inner.decl as usize].test;
        }
        inner.at = At::Inside;
        inner.class = NONE;
        self.body(id, inner);
        if inner.decl != place.decl {
            self.params(id, inner.decl);
            if self.out.decls[inner.decl as usize].member {
                self.asked(id, inner.decl);
            }
        }
    }

    /// Signs that a method answers something that is not in the project.
    fn asked(&mut self, id: NodeId, decl: u32) {
        if self.tree.subtree(id).any(|n| self.tree.node(n).kind == Kind::Super) {
            self.out.decls[decl as usize].root.get_or_insert_with(|| "goes on with the method it replaces".into());
        }
        if self.lang != Lang::Go || !self.out.decls[decl as usize].public {
            return;
        }
        let end = self.tree.child(id, Role::Body).map_or(self.tree.node(id).end, |b| self.tree.node(b).start);
        let head = self.slice(self.tree.node(id).start, end);
        let mut asks = Vec::new();
        for (at, word) in text::words(head) {
            if head[at + word.len()..].starts_with('.') {
                // `import sdktrace "…/sdk/trace"`
                asks.extend(self.imports.get(word).map(|(_, module)| module.clone()));
                asks.extend(self.out.modules.iter().filter(|m| called(m, word)).cloned());
            }
        }
        self.out.decls[decl as usize].asks = asks;
    }

    /// Parameters and body, in the scope they make.
    fn body(&mut self, id: NodeId, inner: Place) {
        let scope = self.scope(id, inner);
        self.scopes.push(scope);
        for child in self.tree.children(id).collect::<Vec<_>>() {
            let node = *self.tree.node(child);
            if node.kind == Kind::Param {
                // The receiver of `func (t T) m()` says whose method it is.
                let receiver = self.lang == Lang::Go && self.tree.name(id).contains('.') && self.tree.child(id, Role::Param) == Some(child);
                if receiver {
                    continue;
                }
                for part in self.tree.children(child).collect::<Vec<_>>() {
                    if self.tree.node(part).role == Role::Pattern {
                        self.defaults(part, inner);
                    } else {
                        self.visit(part, inner);
                    }
                }
            } else {
                self.visit(child, inner);
            }
        }
        self.scopes.pop();
    }

    /// Names of a Rust pattern that stand for a constant, a static or a unit
    /// struct: a use of them, not the binding of a new name. `name @ pattern`
    /// binds `name`, so the target of such an item is left out.
    fn pattern(&mut self, id: NodeId, place: Place) {
        let node = *self.tree.node(id);
        if node.role == Role::Type || node.role == Role::Key {
            return;
        }
        if node.kind == Kind::Name && self.held.contains(self.tree.name(id)) {
            let word = self.tree.name(id).to_owned();
            self.emit(&word, How::Bare, place, false);
            return;
        }
        for child in self.tree.children(id).collect::<Vec<_>>() {
            if node.kind == Kind::Item && self.tree.node(child).role == Role::Target {
                continue;
            }
            self.pattern(child, place);
        }
    }

    /// In a pattern, keys and defaults are read, names are bound.
    fn defaults(&mut self, id: NodeId, place: Place) {
        let node = *self.tree.node(id);
        match node.kind {
            Kind::Name => {}
            Kind::Assign => {
                for child in self.tree.children(id).collect::<Vec<_>>() {
                    match self.tree.node(child).role {
                        Role::Target => self.defaults(child, place),
                        _ => self.visit(child, place),
                    }
                }
            }
            Kind::Map | Kind::List | Kind::Tuple | Kind::Spread | Kind::Entry | Kind::Composite | Kind::Unary | Kind::Binary => {
                if node.kind == Kind::Entry {
                    let key = self.tree.name(id).to_owned();
                    self.emit(&key, How::Member, place, false);
                }
                for child in self.tree.children(id).collect::<Vec<_>>() {
                    self.defaults(child, place);
                }
            }
            _ => self.visit(id, place),
        }
    }

    fn params(&mut self, id: NodeId, decl: u32) {
        let Some(body) = self.tree.child(id, Role::Body) else { return };
        if self.directive(self.tree.node(id).start) {
            return;
        }
        let statements: Vec<_> = self.tree.children(body).collect();
        let real = statements.iter().any(|s| {
            let node = self.tree.node(*s);
            !matches!(node.kind, Kind::Literal | Kind::Throw) && !(node.kind == Kind::Return && self.tree.subtree(*s).skip(1).all(|v| matches!(self.tree.node(v).kind, Kind::Literal)))
        });
        let mut whole = false;
        let mut names: HashSet<&str> = HashSet::new();
        for inner in self.tree.subtree(id).skip(1) {
            let node = self.tree.node(inner);
            match node.kind {
                Kind::Param => {}
                Kind::Literal if node.op == Op::Str && self.lang != Lang::Php => {}
                Kind::Unread | Kind::Opaque | Kind::Super => whole = true,
                _ if node.role == Role::Pattern => {}
                _ => names.extend(text::words(self.tree.name(inner)).map(|w| w.1)),
            }
        }
        whole |= ["locals", "arguments", "eval", "vars", "func_get_args", "compact", "binding", "super", "va_start", "UNUSED", "unused"].iter().any(|w| names.contains(w));
        if !real || whole || self.cached(id) {
            return;
        }
        let mut out = Vec::new();
        for param in self.tree.with_role(id, Role::Param) {
            let node = self.tree.node(param);
            let written = self.slice(node.start, node.end);
            // A metavariable of `macro_rules!` is no parameter: the body is
            // tokens, and reads it where no name stands (`self.$f`, `$v enum`).
            if self.lang == Lang::Rust && written.starts_with('$') {
                continue;
            }
            if node.is(flag::HELD) || node.is(flag::VARIADIC) || node.op != Op::None || written.to_ascii_lowercase().contains("unused") || self.tree.with_role(param, Role::Decorator).next().is_some() {
                continue;
            }
            let before = self.source.get(..node.start as usize).unwrap_or("");
            let before = &before[before.rfind(['(', ',']).unwrap_or(0)..];
            if ["unused", "UNUSED", "ignore"].iter().any(|w| before.contains(w)) {
                continue;
            }
            let mut bound = Vec::new();
            if node.sym != sci_uast::NONE {
                bound.push(self.tree.name(param).trim_start_matches(['$', '&']).to_owned());
            }
            let mut held = Vec::new();
            for pattern in self.tree.with_role(param, Role::Pattern) {
                // `{ a, ...rest }` takes `a` out of the rest.
                if !self.tree.subtree(pattern).any(|p| self.tree.node(p).kind == Kind::Spread) {
                    self.targets(pattern, &mut held);
                }
            }
            bound.extend(held.into_iter().map(|n| self.tree.name(n).to_owned()));
            for name in bound {
                if !self.mentioned(id, body, &name) && name.len() > 1 && !name.starts_with('_') && !matches!(name.as_str(), "self" | "cls" | "this" | "props" | "children") && !self.gives_type(id, param, body) {
                    let line = self.line(node.start + written.find(&name).unwrap_or(0) as u32);
                    out.push((name, line));
                }
            }
        }
        self.out.decls[decl as usize].unread = out;
    }

    /// On a line that the preprocessor reads.
    fn directive(&self, at: u32) -> bool {
        matches!(self.lang, Lang::C | Lang::Cpp) && {
            let before = self.source.get(..at as usize).unwrap_or("");
            // `\` at the end of a line goes on with the one before.
            let mut lines = before.rsplit('\n');
            let mut line = lines.next().unwrap_or("");
            for above in lines.take_while(|l| l.trim_end().ends_with('\\')) {
                line = above;
            }
            line.trim_start().starts_with('#') || line.is_empty() && self.source[at as usize..].starts_with('#')
        }
    }

    /// In a group of constants numbered by `iota`.
    fn counted(&self, at: u32) -> bool {
        let before = self.source.get(..at as usize).unwrap_or("");
        before.rfind("const (").is_some_and(|open| {
            let group = &self.source[open..];
            let end = group.find("\n)").unwrap_or(group.len());
            open + end > at as usize && text::words(&group[..end]).any(|(_, w)| w == "iota")
        })
    }

    /// Named in the body, or by the default of another parameter.
    fn mentioned(&self, function: NodeId, body: NodeId, name: &str) -> bool {
        let here = |id: NodeId| {
            let node = self.tree.node(id);
            // `f(name: other)` and `other.name` speak of something else.
            !matches!(node.kind, Kind::NamedArg | Kind::Param | Kind::Function) && !(node.kind == Kind::Member && node.size > 1) && text::words(self.tree.name(id)).any(|(_, w)| w == name)
        };
        self.tree.subtree(body).any(here)
            || self.tree.children(function).filter(|c| *c != body).any(|c| self.tree.subtree(c).skip(1).any(|n| self.tree.node(n).kind == Kind::Name && self.within_default(c, n) && here(n)))
    }

    /// A keeper of a cache reads every parameter, to make its key:
    /// `@lru_cache`, `@cached(...)`, `@st.cache_data`, `memoize(f)`, `useCallback(f, …)`.
    fn cached(&self, id: NodeId) -> bool {
        if !(self.source.contains("cache") || self.source.contains("memo") || self.source.contains("Memo") || self.source.contains("useCallback") || self.source.contains("useMemo")) {
            return false;
        }
        let keepers = ["lru_cache", "cache", "cached", "memoize", "memoise", "cache_data", "cache_resource", "usecallback", "usememo", "memo"];
        let last = |word: &str| word.rsplit(['.', ':']).next().unwrap_or(word).to_ascii_lowercase();
        if self.tree.with_role(id, Role::Decorator).any(|d| keepers.contains(&last(self.tree.name(d)).as_str())) {
            return true;
        }
        let fname = self.tree.name(id);
        (0..self.tree.nodes.len() as NodeId).any(|n| {
            self.tree.node(n).kind == Kind::Call
                && self.tree.child(n, Role::Callee).is_some_and(|c| keepers.contains(&last(self.tree.name(c)).as_str()))
                && self.tree.with_role(n, Role::Arg).any(|a| {
                    self.tree.subtree(a).contains(&id)
                        || !fname.is_empty() && self.tree.subtree(a).any(|x| self.tree.node(x).kind == Kind::Name && self.tree.name(x) == fname)
                })
        })
    }

    /// The parameter gives a type to the compiler: `_ type: Model.Type`, `Class<T>`,
    /// `KClass<T>`, `new () => T`, `type[T]`, where the type parameter is also
    /// used in the rest of the signature or the body. The caller fixes it.
    fn gives_type(&self, function: NodeId, param: NodeId, body: NodeId) -> bool {
        let Some(ty) = self.tree.child(param, Role::Type) else { return false };
        let (from, to) = (self.tree.node(ty).start, self.tree.node(ty).end);
        let written = self.slice(from, to);
        let squashed: String = written.chars().filter(|c| !c.is_whitespace()).collect();
        let declared: Vec<&str> = self.tree.with_role(function, Role::TypeParam).map(|t| self.tree.name(t)).collect();
        for (_, w) in text::words(written) {
            let named = declared.contains(&w) || self.lang == Lang::Python && w.starts_with(char::is_uppercase);
            let form = named
                && (squashed.contains(&format!("{w}.Type"))
                    || squashed.contains(&format!("Class<{w}>"))
                    || squashed.contains(&format!("KClass<{w}>"))
                    || squashed.contains(&format!("type[{w}]"))
                    || squashed.contains(&format!("Type[{w}]"))
                    || self.lang == Lang::CSharp && squashed.contains(&format!("Func<{w}>"))
                    || squashed.contains("new(") && squashed.contains(&format!("=>{w}")));
            if !form {
                continue;
            }
            if self.mentioned(function, body, w) {
                return true;
            }
            let node = self.tree.node(function);
            let head = self.slice(node.start, self.tree.node(body).start);
            if text::words(head).any(|(at, word)| word == w && !(from <= node.start + at as u32 && node.start + (at as u32) < to)) {
                return true;
            }
        }
        false
    }

    /// In the default of a parameter, or of a part of one.
    fn within_default(&self, param: NodeId, name: NodeId) -> bool {
        self.tree.subtree(param).any(|id| {
            let default = match self.tree.node(id).kind {
                Kind::Assign => self.tree.child(id, Role::Value),
                Kind::Param => self.tree.child(id, Role::Default),
                _ => None,
            };
            default.is_some_and(|d| self.tree.subtree(d).contains(&name))
        })
    }

    /// A class or a function of a script written where a value stands: its own name is not how it is used.
    fn handed_over(&self, id: NodeId) -> bool {
        script(self.lang) && (matches!(self.tree.node(id).role, Role::Arg | Role::Item) || self.lent.contains(&id))
    }

    /// The value takes the name of what holds it.
    fn lend(&mut self, value: Option<NodeId>, holder: &str) {
        self.lent.extend(value.filter(|v| self.tree.node(*v).kind == Kind::Class && self.tree.name(*v) != holder));
    }

    fn class(&mut self, id: NodeId, place: Place) {
        let node = *self.tree.node(id);
        let name = if self.handed_over(id) { String::new() } else { self.tree.name(id).to_owned() };
        let mut inner = place;
        if self.lang == Lang::Python {
            self.marked(id, &name);
        }
        match node.op {
            Op::Namespace => {
                let test = self.tree.with_role(id, Role::Decorator).any(|d| {
                    let node = self.tree.node(d);
                    for_tests(self.slice(node.start, node.end))
                });
                inner.test |= test;
                self.out.spaces.extend(text::words(&name).map(|(_, w)| w.to_owned()));
                let from = self.out.decls.len();
                for child in self.tree.children(id).collect::<Vec<_>>() {
                    match self.tree.node(child).role {
                        Role::Body if self.tree.node(child).kind == Kind::Block => {
                            for part in self.tree.children(child).collect::<Vec<_>>() {
                                self.visit(part, inner);
                            }
                        }
                        Role::Decorator => {}
                        _ => self.visit(child, inner),
                    }
                }
                // `namespace boost { void throw_exception(…) }`: what the library asks for.
                if self.lang == Lang::Cpp && frames::library_space(&name) {
                    for decl in &mut self.out.decls[from..] {
                        decl.root.get_or_insert_with(|| "given to a library".into());
                    }
                }
                // `declare module 'x' { interface Y }` adds to what `x` declares.
                let said = self.source.get(node.start.saturating_sub(8) as usize..node.start as usize + 7).unwrap_or("");
                if script(self.lang) && said.contains("declare") {
                    for decl in &mut self.out.decls[from..] {
                        decl.root.get_or_insert_with(|| "adds to the types of another module".into());
                    }
                }
                return;
            }
            Op::Impl => {
                let bare = text::words(&name).last().map_or("", |w| w.1).to_owned();
                let first = text::words(&name).next().map_or("", |w| w.1).to_owned();
                let owner = self.out.decls.iter().position(|d| matches!(d.kind, "class" | "type") && !d.member && (d.name == bare || d.name == first));
                if let Some(owner) = owner {
                    inner.decl = owner as u32;
                }
                if self.lang == Lang::Swift {
                    // `extension Cart: Shown {}`: what it answers may stand elsewhere.
                    let bases: Vec<_> = self.tree.with_role(id, Role::Base).map(|b| (bare.clone(), text::words(self.tree.name(b)).last().map_or("", |w| w.1).to_owned())).collect();
                    self.out.adds.extend(bases);
                }
                // `#[interface(name = "…")] impl Menu`: a library calls them all.
                let marked = self.lang == Lang::Rust && self.tree.with_role(id, Role::Decorator).any(|d| !frames::passive(Lang::Rust, self.tree.name(d)));
                let promised = marked || self.tree.child(id, Role::Base).is_some();
                inner.test |= owner.is_some_and(|o| self.out.decls[o].test)
                    || self.tree.with_role(id, Role::Decorator).any(|d| self.tree.name(d) == "cfg" && for_tests(self.slice(self.tree.node(d).start, self.tree.node(d).end)));
                inner.class = owner.map_or(NONE, |o| o as u32);
                inner.at = At::Class;
                let from = self.out.decls.len();
                if owner.is_none() {
                    self.outside = first.clone();
                }
                self.members(id, inner);
                self.outside.clear();
                if promised {
                    for decl in &mut self.out.decls[from..] {
                        if decl.member {
                            decl.root.get_or_insert_with(|| if marked { "in a block that a mark gives to a library" } else { "asked for by a trait" }.into());
                        }
                    }
                }
                return;
            }
            _ => {}
        }
        if name.is_empty() || place.at == At::Inside {
            // A type or a class without a name, or local to a function: made to be handed over.
            inner.at = At::Class;
            let from = self.out.decls.len();
            self.members(id, inner);
            // `export default class extends Controller`: what the base calls, if we know it.
            let base = self.tree.child(id, Role::Base).map(|b| self.tree.name(b).to_owned()).unwrap_or_default();
            let known = place.at == At::Top && (base.is_empty() || self.imports.get(&base).is_some_and(|(_, m)| m.contains("stimulus")));
            let called = |name: &str| !base.is_empty() && (matches!(name, "connect" | "disconnect" | "initialize") || ["Changed", "Connected", "Disconnected"].iter().any(|e| name.ends_with(e)));
            for decl in self.out.decls[from..].iter_mut().filter(|d| d.member && d.parent == inner.decl && (!known || called(&d.name))) {
                decl.root.get_or_insert_with(|| "in a class made on the spot, for whoever takes it".into());
            }
            return;
        }
        // A companion is the class itself.
        if self.lang == Lang::Kotlin && place.class != NONE && (name == "Companion" || text::words(self.slice(node.start, node.end).split(['{', ':']).next().unwrap_or("")).any(|(_, w)| w == "companion")) {
            return self.members(id, place);
        }
        let kind = match node.op {
            Op::Alias | Op::Interface | Op::Enum | Op::Trait | Op::Union => "type",
            _ => "class",
        };
        inner.decl = self.declare(id, &name, kind, place);
        inner.class = inner.decl;
        inner.at = At::Class;
        inner.test |= self.out.decls[inner.decl as usize].test;
        if matches!(self.lang, Lang::C | Lang::Cpp) {
            self.values(id, inner.decl);
        }
        self.members(id, inner);
        if node.op == Op::Enum {
            let mut cases: Vec<String> = Vec::new();
            if let Some(body) = self.tree.child(id, Role::Body) {
                for child in self.tree.children(body) {
                    let part = *self.tree.node(child);
                    if self.lang == Lang::Swift && !part.is(flag::STATIC) {
                        continue;
                    }
                    let name = match part.kind {
                        Kind::Let => self.tree.child(child, Role::Target).map_or("", |x| self.tree.name(x)),
                        Kind::Function if part.is(flag::DECLARATION) => self.tree.name(child),
                        _ => "",
                    };
                    if !name.is_empty() && !cases.iter().any(|c| c == name) {
                        cases.push(name.to_owned());
                    }
                }
            }
            self.out.decls[inner.decl as usize].cases = cases;
        }
    }

    /// The values of an enumeration of C are used without its name; a structure
    /// may be there only for the variable that follows it.
    fn values(&mut self, id: NodeId, decl: u32) {
        let node = *self.tree.node(id);
        if node.op == Op::Enum {
            if let Some(body) = self.tree.child(id, Role::Body) {
                let values = self.tree.children(body).filter_map(|v| self.tree.child(v, Role::Target)).map(|t| self.tree.name(t).to_owned());
                self.out.decls[decl as usize].also = values.collect();
            }
        }
        let after = self.slice(node.end, (node.end + 80).min(self.source.len() as u32)).trim_start();
        if !after.starts_with(';') && !self.slice(node.start, node.end).trim_end().ends_with(';') && !after.is_empty() {
            self.out.decls[decl as usize].root.get_or_insert_with(|| "declares a variable too".into());
        }
    }

    fn members(&mut self, id: NodeId, inner: Place) {
        for child in self.tree.children(id).collect::<Vec<_>>() {
            let node = *self.tree.node(child);
            if node.role == Role::Body && node.kind == Kind::Block {
                for part in self.tree.children(child).collect::<Vec<_>>() {
                    self.visit(part, inner);
                }
            } else {
                let outside = Place { at: At::Inside, ..inner };
                self.visit(child, outside);
            }
        }
    }

    fn binding(&mut self, id: NodeId, place: Place) {
        let node = *self.tree.node(id);
        let targets: Vec<_> = self.tree.with_role(id, Role::Target).collect();
        let value = self.tree.child(id, Role::Value);
        let single = targets.first().copied().filter(|_| targets.len() == 1);
        let mut inner = place;
        let name = single.map(|t| self.tree.name(t).to_owned()).unwrap_or_default();
        let kind = single.map(|t| self.tree.node(t).kind);
        // `module.exports = { a, b }` offers names, `__all__ = [...]` too.
        let offered = node.is(flag::DEFAULT) && value.is_some_and(|v| self.top.contains(self.tree.name(v)) && self.tree.node(v).kind == Kind::Name);
        if offered || node.kind == Kind::Assign && single.is_some_and(|t| self.exports_object(t)) || name == "__all__" {
            let line = self.line(node.start);
            // The settings of a tool are read, not offered.
            if let Some(value) = value {
                if self.out.place().is_some() && name != "__all__" { self.visit(value, place) } else { self.offer(value, line, place) }
            }
            return;
        }
        if place.at == At::Top && kind == Some(Kind::Member) && node.role == Role::Child {
            self.out.quiet = false;
        }
        // `sys.stdout = Tee()`: a module keeps it, and calls its methods.
        if let (Some(target), Some(value), Lang::Python) = (single.filter(|_| kind == Some(Kind::Member)), value, self.lang) {
            let mut first = target;
            while let Some(object) = self.tree.child(first, Role::Object) {
                first = object;
            }
            let owner = self.tree.name(first).to_owned();
            if let Some(module) = self.imports.get(&owner).map(|i| i.1.clone()).or_else(|| self.imports_whole(&owner).then_some(owner)) {
                self.given(value, &module);
            }
        }
        self.lend(value, name.rsplit('.').next().unwrap_or(""));
        let lambda = value.filter(|v| matches!(self.tree.node(*v).kind, Kind::Function) && self.tree.name(*v).is_empty() || self.tree.node(*v).is(flag::LAMBDA) && self.tree.node(*v).kind != Kind::Member);
        let known = self.nodes.get(&id).copied();
        // At the top of a file of Ruby, only a capital makes a constant; in Rust, only `let` and its kind.
        let variable = self.lang == Lang::Rust && node.kind == Kind::Assign || self.lang == Lang::Ruby && name.starts_with(|c: char| c.is_lowercase() || c == '_' || c == '$');
        // `init { focus.onChange = ::changed }` stands in the class, and declares nothing.
        let gives = matches!(self.lang, Lang::Java | Lang::Kotlin) && node.kind == Kind::Assign;
        let declares = node.op == Op::None && !name.is_empty() && !variable && !gives;
        if let Some(decl) = known {
            inner.decl = decl;
        } else if declares && kind == Some(Kind::Name) && place.at == At::Top && !(node.kind == Kind::Let && node.is(flag::DECLARATION)) {
            let class = value.is_some_and(|v| self.tree.node(v).kind == Kind::Class);
            let external = matches!(self.lang, Lang::C | Lang::Cpp) && value.is_none() && self.slice(node.start, node.start + 7) == "extern ";
            if !external && (node.kind == Kind::Let || self.first(&name, node.start)) {
                // `pub type SharedClient = Arc<Client>;`: the value is a type, not a constant made of it.
                let typed = value.is_some_and(|v| self.tree.node(v).kind == Kind::Type)
                    || (self.lang == Lang::Rust && {
                        let head = self.slice(node.start, node.end).split('=').next().unwrap_or("");
                        let words: Vec<&str> = text::words(head).map(|(_, w)| w).collect();
                        words.windows(2).any(|w| w[0] == "type" && w[1] == name.as_str())
                    });
                let what = if lambda.is_some() { "function" } else if class { "class" } else if typed { "type" } else { "constant" };
                inner.decl = self.declare(id, &name, what, place);
                if let (true, Some(value)) = (script(self.lang), value) {
                    let value = self.tree.node(value);
                    self.out.decls[inner.decl as usize].also = crate::docs::graphql(self.slice(value.start, value.end));
                }
            }
        } else if declares && place.at == At::Class && place.class != NONE {
            let constant = matches!(self.lang, Lang::Python | Lang::Ruby | Lang::Php | Lang::CSharp | Lang::Rust | Lang::TypeScript | Lang::JavaScript | Lang::Kotlin)
                && name.chars().any(|c| c.is_uppercase())
                && name.chars().all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_')
                || self.lang == Lang::CSharp && self.slice(node.start, node.end).split('=').next().is_some_and(|h| h.contains(" const ") || h.starts_with("const "))
                || self.lang == Lang::Php && self.slice(node.start, node.end).split('=').next().is_some_and(|h| h.contains("const "))
                || stated(self.lang) && {
                    let head = format!("{}{}", self.front(node.start), self.slice(node.start, node.end).split('=').next().unwrap_or(""));
                    ["static final ", "final static ", "const val ", "static let "].iter().any(|w| head.contains(w))
                };
            let enumerated = self.out.decls[place.class as usize].kind == "type";
            if lambda.is_some() && value.is_some() {
                inner.decl = self.declare(id, &name, "function", place);
            } else if constant && !enumerated {
                inner.decl = self.declare(id, &name, "constant", place);
            }
        } else if declares && place.at == At::Top && kind == Some(Kind::Member) && single.is_some_and(|t| self.tree.child(t, Role::Object).is_some_and(|o| self.exports_object(o))) {
            // `exports.load = function () {}`
            self.exported.insert(name.clone());
            // `exports.endpointCount = _countEndpoints`: the name others ask for, and the one here.
            if let Some(v) = value.filter(|v| self.tree.node(*v).kind == Kind::Name) {
                let local = self.tree.name(v).to_owned();
                let original = self.imports.get(&local).map_or_else(|| local.clone(), |i| i.0.clone());
                let original = if matches!(original.as_str(), "*" | "default" | "") { local } else { original };
                if name.as_str() != original.as_str() {
                    let pair = (name.clone(), original.clone());
                    if !self.out.renamed.contains(&pair) {
                        self.out.renamed.push(pair);
                    }
                }
                self.exported.insert(original.clone());
                self.again(&original, self.line(node.start), place);
            }
            inner.decl = self.declare(id, &name, if lambda.is_some() { "function" } else { "constant" }, place);
        }
        if inner.decl != place.decl && self.out.decls[inner.decl as usize].kind == "constant" {
            let calls = value.is_some_and(|v| self.tree.subtree(v).any(|n| matches!(self.tree.node(n).kind, Kind::Call) && !self.within_function(v, n) && !frames::pure(self.tree.child(n, Role::Callee).map_or("", |c| self.tree.name(c)))));
            self.out.decls[inner.decl as usize].effect = calls;
            if calls && place.at == At::Top && script(self.lang) && frames::starts(frames::maker(self.slice(node.start, node.end))) {
                self.started.push(inner.decl);
            }
        }
        if inner.decl != NONE && inner.decl != place.decl {
            inner.test |= self.out.decls[inner.decl as usize].test;
        }
        for child in self.tree.children(id).collect::<Vec<_>>() {
            let part = *self.tree.node(child);
            if part.role == Role::Target {
                // `x += 1` reads x, and `x = 1` needs the variable that another line declares.
                let local = self.tree.name(child).to_owned();
                let given = node.kind == Kind::Assign && place.at == At::Inside && part.kind == Kind::Name && self.scopes.iter().all(|s| s.at(self.bare(&local), part.start).is_none());
                if node.kind == Kind::Let && self.lang == Lang::Rust && place.at != At::Top {
                    self.pattern(child, inner);
                }
                if node.op != Op::None || given {
                    self.visit(child, place);
                } else {
                    self.defaults(child, inner);
                }
            } else if lambda == Some(child) {
                let mut at = inner;
                at.at = At::Inside;
                at.class = NONE;
                self.body(child, at);
                if inner.decl != place.decl {
                    self.params(child, inner.decl);
                }
            } else {
                // The value of a field is not itself a place for members.
                let at = if place.at == At::Class { At::Class } else { inner.at };
                self.visit(child, Place { at: if at == At::Top { At::Inside } else { at }, ..inner });
            }
        }
    }

    /// The names of a list of exports are offered; what else it holds is code.
    fn offer(&mut self, id: NodeId, line: u32, place: Place) {
        let node = *self.tree.node(id);
        match node.kind {
            Kind::Map | Kind::List | Kind::Tuple | Kind::Binary => {
                for part in self.tree.children(id).collect::<Vec<_>>() {
                    self.offer(part, line, place);
                }
            }
            Kind::Entry => {
                let value = self.tree.child(id, Role::Value);
                match value.filter(|v| self.tree.node(*v).kind == Kind::Name) {
                    Some(value) => self.offer(value, line, place),
                    None => self.visit(id, place),
                }
            }
            Kind::Name | Kind::Literal => {
                let word = self.tree.name(id).trim_matches(['"', '\'']).to_owned();
                if self.top.contains(&word) || self.imports.contains_key(&word) {
                    self.named.insert(word.clone());
                    let original = self.imports.get(&word).map_or(word, |i| i.0.clone());
                    self.again(&original, line, place);
                } else {
                    self.visit(id, place);
                }
            }
            _ => self.visit(id, place),
        }
    }

    fn within_function(&self, from: NodeId, to: NodeId) -> bool {
        self.tree.subtree(from).any(|id| self.tree.node(id).kind == Kind::Function && self.tree.subtree(id).contains(&to))
    }

    /// Python declares a name each time it gives it a value: only the first counts.
    fn first(&self, name: &str, at: u32) -> bool {
        !self.out.decls.iter().any(|d| d.name == name && d.parent == NONE && d.span.0 < at)
    }

    /// `shop.Cart.Line`: the classes around what is imported.
    fn classes(&mut self, module: &str, place: Place) {
        for class in module.split('.').filter(|p| p.starts_with(char::is_uppercase)) {
            self.emit(class, How::Bare, place, false);
        }
    }

    /// Imports that nothing in the file names, except where they are the point.
    fn idle(&mut self) {
        let place = Place { decl: NONE, class: NONE, at: At::Top, test: self.out.test };
        let offers = matches!(text::file_name(&self.out.path), "__init__.py" | "mod.rs" | "lib.rs");
        let mut idle: Vec<_> = self.imports.iter().filter(|(local, _)| !self.named.contains(*local)).map(|(_, i)| i.clone()).collect();
        idle.sort();
        if matches!(self.lang, Lang::Java | Lang::Kotlin) {
            // `import static shop.Rates.vat` uses `Rates` as soon as `vat` is used.
            let modules: Vec<String> = self.imports.iter().filter(|(local, _)| self.named.contains(*local)).map(|(_, (_, module))| module.clone()).collect();
            for module in modules {
                self.classes(&module, place);
            }
        }
        for (original, module) in idle {
            match original.as_str() {
                "*" => {}
                "default" => self.emit(&module_key(&module), How::Default, place, false),
                _ if offers => self.again(&original, 1, place),
                _ => self.emit(&original, How::Idle, place, false),
            }
        }
    }

    /// Every word that the source holds outside of its comments must be in the
    /// tree: what the tree lost counts as a use.
    fn missed(&mut self) {
        let comments = comments(self.lang, self.source);
        let mut counts: HashMap<&str, i32> = HashMap::new();
        let mut at = 0;
        let mut code = Vec::new();
        for (from, to) in &comments {
            code.push((at, *from));
            at = *to;
        }
        code.push((at, self.source.len()));
        for (from, to) in code {
            for (_, word) in text::words(self.source.get(from..to).unwrap_or("")) {
                *counts.entry(word.trim_end_matches(['!', '?'])).or_default() += 1;
            }
        }
        for node in &self.tree.nodes {
            if node.sym != sci_uast::NONE {
                for (_, word) in text::words(self.tree.text(node.sym)) {
                    if let Some(count) = counts.get_mut(word.trim_end_matches(['!', '?'])) {
                        *count -= 1;
                    }
                }
            }
        }
        let mut lost: Vec<String> = counts.into_iter().filter(|(_, n)| *n > 0).map(|(w, _)| w.to_owned()).collect();
        lost.sort_unstable();
        let place = Place { decl: NONE, class: NONE, at: At::Top, test: self.out.test };
        for word in lost {
            let plain = |name: &str| name.trim_start_matches('$').trim_end_matches(['!', '?']) == word;
            let own: Vec<String> = self.out.decls.iter().filter(|d| plain(&d.name)).map(|d| d.name.clone()).collect();
            if !own.is_empty() {
                for name in own {
                    self.emit(&name, How::Text, place, false);
                }
            } else if self.top.contains(&word) {
            } else if text::compound(&word) {
                self.emit(&word, How::Text, place, false);
            }
        }
        for (from, to) in comments {
            let line = self.line(from as u32);
            let comment = self.source.get(from..to).unwrap_or("").to_owned();
            self.note(&comment, line);
        }
    }

    /// `$this->$name()`, `Kind::$name()`, `this[name]`: any method of the class
    /// may be the one.
    fn made_members(&mut self) {
        let mut found: Vec<String> = Vec::new();
        let mut own = false;
        match self.lang {
            Lang::Php => {
                own = ["get_class_methods(", "method_exists($this", "ReflectionClass($this"].iter().any(|m| self.source.contains(m));
                for mark in ["->$", "::$"] {
                    for (at, _) in self.source.match_indices(mark) {
                        let rest = &self.source[at + mark.len()..];
                        let called = rest.trim_start_matches(text::is_word).starts_with('(');
                        let object = self.source[..at].rsplit(|c| !text::is_word(c)).next().unwrap_or("");
                        if called {
                            own |= matches!(object, "this" | "self" | "static");
                            found.push(object.to_owned());
                        }
                    }
                }
            }
            // `msg##name`: the preprocessor makes names of pieces.
            Lang::C | Lang::Cpp => {
                for (at, _) in self.source.match_indices("##") {
                    let before = self.source[..at].trim_end().rsplit(|c| !text::is_word(c)).next().unwrap_or("").to_owned();
                    let after: String = self.source[at + 2..].trim_start().chars().take_while(|c| text::is_word(*c)).collect();
                    // Two letters are enough: `my##name`.
                    self.out.made.extend([(before, false), (after, true)].into_iter().filter(|(p, _)| p.len() > 1));
                }
                self.out.made.sort();
                self.out.made.dedup();
            }
            Lang::Java | Lang::Kotlin => {
                for class in jvm::listed(self.source) {
                    own |= class.is_none();
                    found.extend(class);
                }
            }
            Lang::JavaScript | Lang::TypeScript => {
                own = self.source.match_indices("this[").any(|(at, _)| !self.source[at + 5..].starts_with(|c: char| c.is_ascii_digit() || matches!(c, '"' | '\'')));
            }
            _ => {}
        }
        if own {
            found.extend(self.out.decls.iter().filter(|d| d.kind == "class").map(|d| d.name.clone()));
        }
        found.sort();
        found.dedup();
        self.out.made.extend(found.into_iter().filter(|n| !n.is_empty()).map(|n| (format!("{n}."), true)));
    }

    fn settings(&mut self) {
        if self.out.test {
            return;
        }
        // A read stands in code: comments are blanked, and a match that
        // stands in a text is no read, unless the text is its argument.
        let mut quiet = vec![false; self.source.len()];
        for (from, to) in comments(self.lang, self.source) {
            quiet[from..to].fill(true);
        }
        // As many bytes as before: the places stay those of the source.
        let mut masked = String::with_capacity(self.source.len());
        for (at, c) in self.source.char_indices() {
            if quiet[at] && c != '\n' { masked.extend(std::iter::repeat_n(' ', c.len_utf8())) } else { masked.push(c) }
        }
        let mut texts: Vec<(usize, usize)> = Vec::new();
        for id in self.tree.subtree(0) {
            let node = self.tree.node(id);
            match node.kind {
                Kind::Literal => texts.push((node.start as usize, node.end as usize)),
                Kind::Template => {
                    let (mut from, to) = (node.start as usize, node.end as usize);
                    for part in self.tree.children(id) {
                        let part = self.tree.node(part);
                        texts.push((from, part.start as usize));
                        from = part.end as usize;
                    }
                    texts.push((from, to));
                }
                _ => {}
            }
        }
        texts.sort_unstable();
        let in_text = |place: usize| {
            let at = texts.partition_point(|(from, _)| *from <= place);
            at > 0 && place < texts[at - 1].1
        };
        let mut found = Vec::new();
        let mut prefixes: Vec<String> = Vec::new();
        for (line, written) in masked.lines().enumerate() {
            let line = line as u32 + 1;
            let from = self.starts[(line - 1) as usize] as usize;
            for (at, name, prefix) in crate::environment::reads(written) {
                if in_text(from + at) {
                    continue;
                }
                if prefix {
                    if !prefixes.iter().any(|p| p == name) {
                        prefixes.push(name.to_owned());
                    }
                } else {
                    let read = (name.to_owned(), line, "environment");
                    if !found.contains(&read) {
                        found.push(read);
                    }
                }
            }
            found.extend(crate::options::reads(written).into_iter().map(|n| (n.to_owned(), line, "option")));
        }
        self.out.settings = found;
        self.out.prefixes = prefixes;
    }
}

/// `#[cfg(test)]`, not `#[cfg(any(unix, test))]`, which the program holds too.
fn for_tests(mark: &str) -> bool {
    let mark: String = mark.split_whitespace().collect();
    text::words(&mark).any(|(_, w)| w == "test") && !mark.contains("not(test") && !mark.contains("any(")
}

/// `#[cfg(test)] mod name;` and `mod name;` without it, each in its own list.
fn mods(source: &str) -> (Vec<String>, Vec<String>) {
    let (mut test, mut prod) = (Vec::new(), Vec::new());
    let mut marked = false;
    for line in source.lines().map(str::trim) {
        if let Some(name) = line.strip_suffix(';').and_then(|l| l.rsplit_once("mod ")).filter(|(before, _)| before.is_empty() || before.starts_with("pub") || before.starts_with("#[")) {
            if marked || line.starts_with("#[cfg(") && for_tests(line) {
                test.push(name.1.to_owned());
            } else {
                prod.push(name.1.to_owned());
            }
            marked = false;
        } else if line.starts_with("#[") {
            marked |= line.starts_with("#[cfg(") && for_tests(line);
        } else if !line.starts_with("//") {
            marked = false;
        }
    }
    (test, prod)
}

/// Is this what Go calls a module: `gofakes3`, `redis` for `redis.v9`?
fn called(module: &str, name: &str) -> bool {
    let last = |m: &str| m.rsplit(['.', '/', '-']).next() == Some(name);
    last(module) || last(module.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches(".v"))
}

/// `./a/page.jsx`, `a.b.page`: what other files call this module.
pub fn module_key(module: &str) -> String {
    let path = module.trim_end_matches('/');
    let slashed = module.contains('/') || module.starts_with(['.', '@', '~']) && !module.contains(|c: char| c.is_alphanumeric());
    let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if matches!(last, "." | ".." | "" | "@" | "~") {
        return "index".into();
    }
    if slashed || module.starts_with('.') {
        // The extension goes, and what makes `name.config`.
        let bare = last.trim_start_matches('.');
        return bare.split('.').next().unwrap_or(bare).to_owned();
    }
    last.rsplit(['.', ':']).next().unwrap_or(last).to_owned()
}

fn without_holes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0u32;
    let mut before = ' ';
    for c in text.chars() {
        match c {
            '{' if depth > 0 || matches!(before, '$' | '#') || !before.is_whitespace() && before != '{' => depth += 1,
            '}' if depth > 0 => {
                depth -= 1;
                out.push(' ');
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
        before = c;
    }
    // Not holes after all: braces of a page or of a query.
    if depth > 0 { text.to_owned() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(facts: &Facts, how: How) -> Vec<&str> {
        let mut out: Vec<_> = facts.uses.iter().filter(|u| u.how == how).map(|u| u.word.as_str()).collect();
        out.dedup();
        out
    }

    #[test]
    fn a_local_name_is_not_a_use() {
        let facts = read("a.js", "import { load, save as keep } from './store';\nexport function run(load2) { const total = load(); keep(total, load2); }\nfunction total() {}\n").unwrap();
        assert_eq!(names(&facts, How::Bare), ["load", "save"]);
        assert_eq!(facts.renamed, [("keep".to_owned(), "save".to_owned())]);
        assert!(names(&facts, How::Here).is_empty());
        assert_eq!(facts.decls.iter().map(|d| (d.name.as_str(), d.reach)).collect::<Vec<_>>(), [("run", Reach::Project), ("total", Reach::File)]);
    }

    #[test]
    fn a_called_ruby_name_is_the_method_not_the_variable() {
        let uses_t = |facts: &Facts| facts.uses.iter().any(|u| u.word == "t" && matches!(u.how, How::Bare | How::Own(_)));
        let called = read("a.rb", "class B\n  def run(q)\n    t = t(q)\n    t.to_s\n  end\n  def t(q)\n    q\n  end\nend\n").unwrap();
        assert!(uses_t(&called), "{:?}", called.uses);
        let bare = read("a.rb", "class B\n  def run(q)\n    t = 1\n    t.to_s\n  end\n  def t(q)\n    q\n  end\nend\n").unwrap();
        assert!(!uses_t(&bare), "{:?}", bare.uses);
    }

    #[test]
    fn exports_are_not_uses() {
        let facts = read("a.js", "const { a } = require('./b');\nfunction one() {}\nfunction two() { one(); }\nmodule.exports = { one, two };\n").unwrap();
        assert_eq!(names(&facts, How::Here), ["one"]);
        assert_eq!(names(&facts, How::Again), ["one", "two"]);
        let facts = read("a.py", "__all__ = ['f']\ndef f():\n    \"\"\"Calls old_name.\"\"\"\n    return 1\n").unwrap();
        assert_eq!(names(&facts, How::Again), ["f"]);
        assert!(names(&facts, How::Text).is_empty());
        assert_eq!(facts.noted.get("old_name"), Some(&3));
    }

    #[test]
    fn names_made_at_run_time() {
        let facts = read("a.py", "class A:\n    def go(self, k):\n        getattr(self, f'do_{k}')()\n        getattr(self, k)\n").unwrap();
        assert!(facts.made.contains(&("do_".into(), false)) && facts.made.contains(&("A.".into(), true)));
        let facts = read("a.js", "export const all = import.meta.glob('./modules/*.js');\nconst p = (n) => import(`./pages/${n}`);").unwrap();
        assert_eq!(names(&facts, How::Folder), ["/modules", "/pages"]);
        let facts = read("web/src/a.ts", "const p = (n) => [import(`../lang/${n}`), import(`@/ui/icons/${n}.tsx`), import(`./${n}`)];").unwrap();
        assert_eq!(names(&facts, How::Folder), ["/web/lang", "/web/src", "ui/icons"]);
    }

    #[test]
    fn parameters_never_read() {
        let facts = read("a.jsx", "export function Card({ title, extra = 1 }, _x) { return <b>{title}</b>; }\nfunction g(a, by) { return a; }").unwrap();
        assert_eq!(facts.decls[0].unread, [("extra".to_owned(), 1)]);
        assert_eq!(facts.decls[1].unread, [("by".to_owned(), 2)]);
        let facts = read("a.py", "def f(a, b):\n    raise NotImplementedError\ndef g(a, by=1):\n    return h(by=a)\n").unwrap();
        assert!(facts.decls[0].unread.is_empty());
        assert_eq!(facts.decls[1].unread, [("by".to_owned(), 3)]);
        // Metavariables of a macro are no parameters, even read as `self.$to`
        // or as a visibility: a parameter of a real function still is told.
        let facts = read("a.rs", "fn f(a: u8, by: u8) -> u8 { a }\nmacro_rules! s { ($t:ty, $to:ident) => { impl S for $t { fn g(&self) { self.$to(); } } }; }\nmacro_rules! e { ($v:vis enum $t:ident { $( $x:ident => $y:literal ),+ }) => { $v enum $t { $( $x ),+ } impl $t { fn g(&self) {} } }; }\n").unwrap();
        assert_eq!(facts.decls[0].unread, [("by".to_owned(), 1)], "{:?}", facts.decls.iter().map(|d| &d.unread).collect::<Vec<_>>());
        assert!(facts.decls.iter().all(|d| d.unread.iter().all(|(n, _)| !matches!(n.as_str(), "t" | "to" | "v"))), "{:?}", facts.decls.iter().map(|d| (d.name.as_str(), &d.unread)).collect::<Vec<_>>());
        // A parameter that gives a type is read by the compiler, when the type
        // parameter stands elsewhere too; the plain one beside it is still told.
        let facts = read("a.swift", "struct S {\n    func all<Model>(_ modelType: Model.Type, by: Int) -> Int {\n        let rows: [Model] = []\n        return by + rows.count\n    }\n}\n").unwrap();
        assert!(facts.decls.iter().all(|d| d.unread.iter().all(|(n, _)| n != "modelType")), "{:?}", facts.decls.iter().map(|d| (d.name.as_str(), &d.unread)).collect::<Vec<_>>());
        // The parameters of a function under a keeper of a cache are its key.
        let facts = read("a.py", "from functools import lru_cache\n\n@lru_cache(maxsize=64)\ndef read_it(path, size, mtime_ns):\n    return open(path).read()\n\ndef plain(path, size):\n    return open(path).read()\n").unwrap();
        assert!(facts.decls[0].unread.is_empty(), "{:?}", facts.decls[0].unread);
        assert_eq!(facts.decls[1].unread, [("size".to_owned(), 7)], "{:?}", facts.decls.iter().map(|d| (d.name.as_str(), &d.unread)).collect::<Vec<_>>());
    }

    #[test]
    fn modules_by_the_name_others_give_them() {
        for (module, key) in [("./a/page.jsx", "page"), ("a.b.page", "page"), ("..", "index"), ("./", "index"), ("@/lib/x", "x"), (".store", "store"), ("os", "os")] {
            assert_eq!(module_key(module), key, "{module}");
        }
    }

    #[test]
    fn who_may_name_it() {
        let facts = read("a.c", "static int\nf(int a)\n{\n\treturn a;\n}\nint g(void) { return 1; }\n").unwrap();
        assert_eq!(facts.decls.iter().map(|d| d.reach).collect::<Vec<_>>(), [Reach::File, Reach::Project]);
        let facts = read("a.rs", "#[cfg(test)]\nmod tests {\n    fn help() {}\n}\nstruct S;\nimpl Clone for S { fn clone(&self) -> S { S } }\nimpl S { fn n() {} }\n").unwrap();
        assert!(facts.decls[0].test);
        assert!(facts.decls[2].root.is_some() && facts.decls[3].root.is_none());
        assert_eq!(facts.decls[3].path, "S.n");
    }

    #[test]
    fn a_question_to_the_type_checker_is_a_root() {
        let root = |facts: &Facts, name: &str| facts.decls.iter().find(|d| d.name == name).is_some_and(|d| d.root.is_some());
        let facts = read("a.py", "class Local:\n    pass\n\nclass API:\n    def start(self):\n        pass\n\ndef _is_app(app: Local) -> API:\n    return app\n\ndef same(x: Local) -> Local:\n    return x\n").unwrap();
        assert!(root(&facts, "_is_app") && !root(&facts, "same"), "{:?}", facts.decls.iter().map(|d| (d.name.as_str(), d.root.as_deref())).collect::<Vec<_>>());
        let facts = read("a.ts", "type A = { a: number };\ntype B = { b: string };\nconst _check: A = {} as B;\nconst plain: A = {} as B;\n").unwrap();
        assert!(root(&facts, "_check") && !root(&facts, "plain"), "{:?}", facts.decls.iter().map(|d| (d.name.as_str(), d.root.as_deref())).collect::<Vec<_>>());
        let facts = read("a.rs", "fn _assert_send<T: Send>() {}\nfn helper<T: Send>() {}\n").unwrap();
        assert!(root(&facts, "_assert_send") && !root(&facts, "helper"), "{:?}", facts.decls.iter().map(|d| (d.name.as_str(), d.root.as_deref())).collect::<Vec<_>>());
    }

    /// The tests read all of them; the program tells nothing of two.
    #[test]
    fn languages_that_speak() {
        assert!(speaks(Lang::Kotlin) && speaks(Lang::Python) && speaks(Lang::Swift) && speaks(Lang::Java));
    }
}
