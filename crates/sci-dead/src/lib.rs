#![forbid(unsafe_code)]
//! What nothing uses: functions, classes, constants, files, parameters,
//! settings and dependencies.
//!
//! Every file is read alone (`read`): what it declares, what it names. Then
//! everything that runs by itself is a root (`frames`: frameworks, tests, tools;
//! `entries`: files a framework opens; `packages`: what a library offers), and what the roots reach is alive
//! (`link`). A doubt counts as a use: a name in a string, a page, a script, a
//! name made at run time.
mod apple;
mod cargo;
mod cut;
mod depends;
mod docs;
mod engines;
mod entries;
mod environment;
mod frames;
mod hosts;
mod gate;
mod go;
mod jvm;
mod kept;
mod link;
mod lost;
mod offers;
mod options;
mod packages;
mod php;
mod read;
mod shipped;
mod size;
mod suites;
mod text;
mod trim;
mod walks;

pub use gate::{MAYBE, RING};
pub use lost::{block, lost, past, title, Lost, SHOWN};
pub use packages::Library;
pub use size::{size, Size};
pub use trim::{trim, Asked, Gone, Kept, Trimmed};

use link::{From as Holder, Graph, Id, OFFERED, Outside};
use read::{Facts, How, NONE};
use memchr::memmem::Finder;
use sci_engine::aside::Aside;
use sci_engine::files::{self, Skipped};
use sci_engine::theirs::{self, Head, Theirs};
use sci_langs::script;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::Path;
use text::What;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub path: String,
    pub line: u32,
    pub end: u32,
    pub name: String,
    /// function, class, type, constant, file, export, parameter, environment,
    /// option or dependency.
    pub kind: &'static str,
    /// `unused` and `local_export` passed the last gate. The others did not, or
    /// are of another kind: `small` (true, a few lines), `chain` (only dead code
    /// names it, and no answer above holds it all), `doubtful`,
    /// `test_only`, `dependency`, `parameter`, `setting`.
    pub group: &'static str,
    pub lines: u32,
    /// Lines that go away in all, with what falls with it.
    pub total: u32,
    /// Nothing at all names it, and nothing tells against removing it.
    pub safe: bool,
    pub why: String,
    /// What to look at before removing it.
    pub check: Vec<String>,
    /// What only it uses, and what stands inside.
    pub falls_with: Vec<String>,
    /// The dead code that alone uses this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used_by: Option<String>,
    #[serde(skip)]
    id: Option<Id>,
    #[serde(skip)]
    file: Option<usize>,
    /// What it names and nothing alive does.
    #[serde(skip)]
    children: Vec<Id>,
    /// Tests reach it.
    #[serde(skip)]
    tested: bool,
    /// Dead files that load this one.
    #[serde(skip)]
    loaders: Vec<usize>,
    /// Where it is written, a file and its bytes: itself, its other forms, what
    /// announces it elsewhere. Of an export, every name of the file told with it.
    #[serde(skip)]
    pub spans: Vec<(String, u32, u32)>,
    /// Its name in the lists that offer it again: they lose it too.
    #[serde(skip)]
    offers: Vec<(String, u32, u32)>,
    /// Something tells against removing it without a look.
    #[serde(skip)]
    pub risky: bool,
    /// How many others, told nowhere else, go with it.
    #[serde(skip)]
    pub others: usize,
    /// The tests that name it, when they are all that does.
    #[serde(skip)]
    tests: Vec<suites::Tester>,
}

/// Files as a change would leave them: their new text, or nothing.
pub type Over = BTreeMap<String, Option<String>>;

#[derive(Debug, Serialize)]
pub struct Report {
    pub found: Vec<Finding>,
    /// Files read as code, and all those searched for names.
    pub files_read: usize,
    pub files_searched: usize,
    pub files_unread: usize,
    /// Code of others, kept in the project: searched for names, never told.
    #[serde(rename = "files_of_others", serialize_with = "count", skip_serializing_if = "Vec::is_empty")]
    pub theirs: Vec<String>,
    /// Code in languages that are not read: only its words are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_read: Option<String>,
    /// Lines of the files read as code.
    pub lines_read: u64,
    /// Packages offered to other projects, whose public names are kept.
    pub libraries: Vec<Library>,
    /// Public names of those that nothing here uses.
    pub offered: usize,
    /// Answers left out of a short report, by group.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub held_back: BTreeMap<&'static str, usize>,
}

fn count<S: serde::Serializer>(files: &[String], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_u64(files.len() as u64)
}

/// A project, and where what its files say may be kept from one run to the next.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub root: &'a Path,
    pub cache: Option<&'a Path>,
}

impl<'a, P: AsRef<Path> + ?Sized> From<&'a P> for At<'a> {
    fn from(root: &'a P) -> Self {
        Self { root: root.as_ref(), cache: None }
    }
}

struct Text {
    path: String,
    what: What,
    text: String,
}

/// The whole project is searched even when `under` restricts the answers.
pub fn analyze<'a>(at: impl Into<At<'a>>, under: &str) -> io::Result<Report> {
    let at = at.into();
    study(at, &Over::new(), |_| true, |work| {
        work.code();
        work.settings();
        work.dependencies();
    })
    .and_then(|report| trim::checked(at, report.sorted(under)))
}

/// Declarations and files alone: what [`Report::short`] gives, in less time. Of a
/// file that is not `judged` only the words are read: each is a use, even in a comment.
pub fn code<'a>(at: impl Into<At<'a>>, under: &str, judged: impl Fn(&str) -> bool) -> io::Result<Report> {
    study(at.into(), &Over::new(), judged, |work| work.code()).map(|report| report.sorted(under))
}

/// The same for the whole project, once `over` is written.
pub fn after(at: At<'_>, over: &Over) -> io::Result<Report> {
    study(at, over, |_| true, |work| {
        work.testing = true;
        work.code();
    }).map(|report| report.sorted(""))
}

/// How what runs reaches each declaration of this name: one line a step.
pub fn why(root: &Path, name: &str) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    study(root.into(), &Over::new(), |_| true, |work| {
        let alive = work.graph.alive(false);
        for id in (0..alive.decls.len()).filter(|id| work.graph.decl(*id).name == name || work.graph.decl(*id).path == name) {
            out.push(format!("{}: {}", work.place(id), if alive.decls[id] { "used" } else { "not used" }));
            for step in alive.way(id).into_iter().filter(|_| alive.decls[id]) {
                out.push(match step {
                    Holder::Decl(d) => format!("  {} {}", work.place(d), work.graph.roots[d].as_deref().unwrap_or("")),
                    Holder::File(f) => format!("  {} runs or is loaded", work.files[f].path),
                });
            }
        }
    })?;
    Ok(out)
}

/// One place where a name is given without a call.
#[derive(Clone, Debug, Default)]
pub struct NamedPlace {
    pub path: String,
    pub line: u32,
    pub text: String,
    /// A line of code, not of prose, settings or data.
    pub code: bool,
    /// False when another definition of the name may be the one meant.
    pub sure: bool,
    /// A `#define` may put this name together with a macro.
    pub made: bool,
}

/// Places where a name is given without a call: the first five, code before
/// prose, and how many are left, documents among them.
#[derive(Clone, Debug, Default)]
pub struct NamedList {
    pub places: Vec<NamedPlace>,
    pub more: usize,
    pub documents: usize,
    /// Where a constant, a variable or a type of this name is declared.
    pub declared: Vec<(String, u32)>,
}

#[derive(Default)]
struct FileNamed {
    code_places: Vec<NamedPlace>,
    doc_places: Vec<NamedPlace>,
    code: usize,
    docs: usize,
}

fn named_text(root: &Path, path: &str) -> Option<String> {
    match files::text(&root.join(path)) {
        Ok(text) => Some(text),
        Err(Skipped::TooLarge) if files::code(root, path) => files::large(&root.join(path)).ok(),
        Err(_) => None,
    }
}

/// The word stands in the text, as a word.
fn holds(text: &str, word: &str) -> bool {
    text.contains(word) && text::words(text).any(|(_, token)| token.trim_end_matches(['!', '?']) == word)
}

/// What the search of a name needs of a file, taken from one reading of it.
struct NamedFile {
    decls: Vec<read::Decl>,
    imports: Vec<(u32, u32)>,
    spaces: Vec<(u32, u32, String)>,
    strings: Vec<(u32, u32)>,
    /// Spans of `&name` and `#selector(name)`: a naming, though `(` follows.
    refs: Vec<(u32, u32)>,
    /// Bindings of the word itself: name, span of its name, span where it holds.
    locals: Vec<(u32, u32, u32, u32)>,
    /// Names bound in the file, with a type known where it is.
    typed: Vec<read::Typed>,
    /// Members reached through a value made in place: span of the member, its name, the type made.
    made: Vec<(u32, u32, String, String)>,
    /// Names imported or offered again under another: the new name, the one it had.
    renamed: Vec<(String, String)>,
    /// Types written for another: the alias, the type it stands for.
    aliases: Vec<(String, String)>,
    /// Spans of types written in the file.
    types: Vec<(u32, u32)>,
    /// Spans of keys of an object, a schema or a type, and of literal values under a key.
    keys: Vec<(u32, u32)>,
    /// Words its imports bring in: module parts, names as written and as bound here.
    imports_named: Vec<String>,
    lang: sci_uast::Lang,
}

/// A line cut to 160 characters around the word at `at`, a byte offset in it.
/// Shorter lines stand as they are, trimmed.
fn quoted(line: &str, at: usize, word: &str) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() <= 160 {
        return trimmed.to_owned();
    }
    let chars: Vec<char> = line.chars().collect();
    let total = chars.len();
    let start_of_word = line[..at.min(line.len())].chars().count();
    let word_len = word.chars().count().min(total - start_of_word.min(total));
    let room = 160usize;
    let mut start = start_of_word.saturating_sub(room.saturating_sub(word_len) / 2);
    let mut end = (start + room).min(total);
    if end < start_of_word + word_len {
        end = (start_of_word + word_len).min(total);
        start = end.saturating_sub(room).min(start_of_word);
    }
    if end - start < room {
        start = end.saturating_sub(room);
    }
    // The ellipses count in the 160: give back the side farther from the word.
    while (end - start) + usize::from(start > 0) + usize::from(end < total) > room {
        if end < total && end.saturating_sub(start_of_word + word_len) >= start_of_word.saturating_sub(start) {
            end -= 1;
        } else if start > 0 && start_of_word.saturating_sub(start) >= end.saturating_sub(start_of_word + word_len) {
            start += 1;
        } else if end < total {
            end -= 1;
        } else {
            start += 1;
        }
    }
    let head = if start > 0 { "…" } else { "" };
    let tail = if end < total { "…" } else { "" };
    let middle: String = chars[start..end].iter().collect();
    format!("{head}{}{tail}", middle.trim())
}

/// Whether the word at `at` is the name of a `package`, `namespace` or
/// `module` declaration: `package main`, `namespace a.b`, `module Main`.
fn declares(text: &str, from: usize, at: usize) -> bool {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$');
    let mut pos = at;
    loop {
        let mut i = pos;
        while i > from && matches!(bytes[i - 1], b' ' | b'\t') {
            i -= 1;
        }
        if i == from {
            return false;
        }
        let sep = if matches!(bytes[i - 1], b'.' | b'\\') {
            1
        } else if bytes[i - 1] == b':' && i >= 2 && bytes[i - 2] == b':' {
            2
        } else {
            0
        };
        if sep > 0 {
            i -= sep;
            while i > from && matches!(bytes[i - 1], b' ' | b'\t') {
                i -= 1;
            }
            let seg_end = i;
            while i > from && word(bytes[i - 1]) {
                i -= 1;
            }
            if i == seg_end {
                return false;
            }
            pos = i;
            continue;
        }
        let seg_end = i;
        while i > from && word(bytes[i - 1]) {
            i -= 1;
        }
        let first = std::str::from_utf8(&bytes[i..seg_end]).unwrap_or("");
        if !matches!(first, "package" | "namespace" | "module") {
            return false;
        }
        let mut j = i;
        while j > from && matches!(bytes[j - 1], b' ' | b'\t') {
            j -= 1;
        }
        return j == from || matches!(bytes[j - 1], b';' | b'{');
    }
}

/// Whether `path` is a workflow file, where branch filters stand.
fn workflow(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    (lower.starts_with(".github/workflows/") || lower.contains("/.github/workflows/")) && (lower.ends_with(".yml") || lower.ends_with(".yaml"))
}

/// The bytes of the values of a branch filter: `branches: [main]`, or a list under it.
fn filter_values(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut key: Option<usize> = None;
    let mut flow = false;
    let mut start = 0usize;
    for chunk in text.split_inclusive('\n') {
        let raw = chunk.strip_suffix('\n').unwrap_or(chunk);
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let end = start + line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let item = trimmed == "-" || trimmed.starts_with("- ") || trimmed.starts_with("-\t");
        if flow {
            let to = trimmed.find(']').map_or(end, |at| start + indent + at + 1);
            out.push((start, to));
            flow = !trimmed.contains(']');
        } else if trimmed.is_empty() {
            // A blank line ends nothing.
        } else if key.is_some_and(|at| indent >= at) && item {
            out.push((start, end));
        } else {
            key = None;
            if !item {
                if let Some(colon) = trimmed.find(':').filter(|c| *c + 1 == trimmed.len() || matches!(trimmed.as_bytes()[*c + 1], b' ' | b'\t')) {
                    let name = trimmed[..colon].trim().trim_matches(['"', '\'']);
                    if matches!(name, "branches" | "branches-ignore" | "tags" | "tags-ignore") {
                        let rest = &trimmed[colon + 1..];
                        let value = rest.trim_start();
                        let from = start + indent + colon + 1 + (rest.len() - value.len());
                        if let Some(inside) = value.strip_prefix('[') {
                            out.push((from, inside.find(']').map_or(end, |at| from + 1 + at + 1)));
                            flow = !inside.contains(']');
                        } else if !value.is_empty() && !value.starts_with('#') {
                            out.push((from, end));
                        } else {
                            key = Some(indent);
                        }
                    }
                }
            }
        }
        start += chunk.len();
    }
    out
}

/// Where `word` is bound by a statement of this file: its name's span, and
/// where it holds from the end of its statement to the end of the block around it.
fn locals_of(tree: &sci_uast::Tree, word: &str) -> Vec<(u32, u32, u32, u32)> {
    fn walk(tree: &sci_uast::Tree, id: sci_uast::NodeId, word: &str, scopes: &mut Vec<u32>, out: &mut Vec<(u32, u32, u32, u32)>) {
        let node = *tree.node(id);
        let pushed = matches!(node.kind, sci_uast::Kind::Function | sci_uast::Kind::Block | sci_uast::Kind::Class);
        if pushed {
            scopes.push(node.end);
        }
        let scope_end = *scopes.last().unwrap_or(&node.end);
        let mut bound: Vec<(u32, u32)> = Vec::new();
        if matches!(node.kind, sci_uast::Kind::Let | sci_uast::Kind::Assign | sci_uast::Kind::Catch) {
            for target in tree.with_role(id, sci_uast::Role::Target) {
                for inner in tree.subtree(target) {
                    let found = tree.node(inner);
                    if found.kind == sci_uast::Kind::Name && tree.name(inner).trim_start_matches(['$', '@', '#']).trim_end_matches('=') == word {
                        bound.push((found.start, found.end));
                    }
                }
            }
        }
        if node.kind == sci_uast::Kind::Param {
            if tree.name(id).trim_start_matches(['$', '@', '#']).trim_end_matches('=') == word {
                bound.push((node.start, node.end));
            }
            for pattern in tree.with_role(id, sci_uast::Role::Pattern) {
                for inner in tree.subtree(pattern) {
                    let found = tree.node(inner);
                    if found.kind == sci_uast::Kind::Name && tree.name(inner).trim_start_matches(['$', '@', '#']).trim_end_matches('=') == word {
                        bound.push((found.start, found.end));
                    }
                }
            }
        }
        for (from, to) in bound {
            out.push((from, to, node.end, scope_end));
        }
        for child in tree.children(id).collect::<Vec<_>>() {
            walk(tree, child, word, scopes, out);
        }
        if pushed {
            scopes.pop();
        }
    }
    let mut out = Vec::new();
    walk(tree, 0, word, &mut Vec::new(), &mut out);
    out
}

fn named_file(path: &str, text: &str, word: &str) -> Option<NamedFile> {
    let tree = sci_langs::read(path, text)?;
    let facts = read::read_tree(path, text, text::is_test(path), &tree)?;
    let imports = (0..tree.nodes.len() as u32)
        .map(|id| tree.node(id))
        .filter(|node| matches!(node.kind, sci_uast::Kind::Import | sci_uast::Kind::ImportName))
        .map(|node| (node.start, node.end))
        .collect();
    let mut strings: Vec<(u32, u32)> = (0..tree.nodes.len() as u32)
        .map(|id| tree.node(id))
        .filter(|node| node.kind == sci_uast::Kind::Literal && matches!(node.op, sci_uast::Op::Str | sci_uast::Op::Regex | sci_uast::Op::Bytes))
        .map(|node| (node.start, node.end))
        .collect();
    // The text between the holes of a template is a string too, though no
    // literal holds it: `f"{x}/register"`, `"tr ... {out}"`.
    for id in 0..tree.nodes.len() as u32 {
        let node = tree.node(id);
        if node.kind != sci_uast::Kind::Template {
            continue;
        }
        let mut from = node.start;
        for child in tree.children(id) {
            let part = tree.node(child);
            if from < part.start {
                strings.push((from, part.start));
            }
            from = from.max(part.end);
        }
        if from < node.end {
            strings.push((from, node.end));
        }
    }
    let refs = (0..tree.nodes.len() as u32)
        .map(|id| tree.node(id))
        .filter(|node| node.kind == sci_uast::Kind::Unary && node.op == sci_uast::Op::Ref)
        .map(|node| (node.start, node.end))
        .collect();
    let locals = locals_of(&tree, word);
    // `struct Adapter { Adapter() { reg(Init); } } adapter;` holds code: it is no name of a type.
    let holds_code = |id: u32| {
        let node = tree.node(id);
        let braced = matches!(tree.lang, sci_uast::Lang::C | sci_uast::Lang::Cpp) && text.get(node.start as usize..node.end as usize).is_some_and(|t| t.contains('{'));
        braced || tree.subtree(id).any(|n| matches!(tree.node(n).kind, sci_uast::Kind::Function | sci_uast::Kind::Class))
    };
    let types: Vec<(u32, u32)> = (0..tree.nodes.len() as u32)
        .filter(|id| tree.node(*id).kind == sci_uast::Kind::Type && tree.node(*id).role != sci_uast::Role::TypeParam && !holds_code(*id))
        .map(|id| (tree.node(id).start, tree.node(id).end))
        .collect();
    let mut keys: Vec<(u32, u32)> = Vec::new();
    let mut imports_named: Vec<String> = Vec::new();
    for id in 0..tree.nodes.len() as u32 {
        let node = tree.node(id);
        if node.kind == sci_uast::Kind::Import {
            imports_named.extend(text::words(tree.name(id)).map(|(_, w)| w.to_owned()));
            for child in tree.children(id).filter(|c| tree.node(*c).kind == sci_uast::Kind::ImportName) {
                imports_named.push(tree.name(child).to_owned());
                if let Some(target) = tree.child(child, sci_uast::Role::Target) {
                    imports_named.push(tree.name(target).to_owned());
                }
            }
        }
        if node.kind != sci_uast::Kind::Entry {
            continue;
        }
        if let Some(key) = tree.child(id, sci_uast::Role::Key) {
            let key = tree.node(key);
            keys.push((key.start, key.end));
        } else if !tree.name(id).is_empty() && tree.child(id, sci_uast::Role::Value).is_some_and(|v| tree.node(v).start > node.start) {
            // An identifier key stands as the entry's own name, at its start.
            keys.push((node.start, node.start + tree.name(id).len() as u32));
        }
        if let Some(value) = tree.child(id, sci_uast::Role::Value) {
            let value = tree.node(value);
            // `{ task: 'send_mail' }` names a function; `{ status: 'complete' }` does not.
            if value.kind == sci_uast::Kind::Literal && !text::compound(word) {
                keys.push((value.start, value.end));
            }
        }
    }
    let mut aliases: Vec<(String, String)> = Vec::new();
    for id in 0..tree.nodes.len() as u32 {
        let node = tree.node(id);
        if node.kind != sci_uast::Kind::Class || node.op != sci_uast::Op::Alias {
            continue;
        }
        let alias = tree.name(id);
        let original = tree.child(id, sci_uast::Role::Type).or_else(|| tree.child(id, sci_uast::Role::Base)).map_or("", |c| tree.name(c));
        if !alias.is_empty() && !original.is_empty() && alias != original {
            aliases.push((alias.to_owned(), original.to_owned()));
        }
    }
    Some(NamedFile { decls: facts.decls, imports, spaces: spaces_of(&tree), strings, refs, locals, typed: facts.typed, made: facts.receivers, renamed: facts.renamed, aliases, types, keys, imports_named, lang: tree.lang })
}

/// The word at `at` in the string `slice` names it: the whole string is the
/// word, or a path ends in it (`"app.run"`, `"Class::run"`). A sentence, a
/// URL path (`"/register"`) and markup (`"<tr"`) do not.
fn names_it(slice: &str, word: &str, at: usize) -> bool {
    let bytes = slice.as_bytes();
    let quote = |b: u8| matches!(b, b'"' | b'\'' | b'`');
    let mut lo = bytes.iter().position(|b| quote(*b)).filter(|at| *at <= 3).map_or(0, |at| at + 1);
    let mut hi = bytes.len();
    while hi > lo && bytes[hi - 1] == b'#' {
        hi -= 1;
    }
    if hi > lo && quote(bytes[hi - 1]) {
        hi -= 1;
    }
    if lo > at {
        lo = at;
    }
    let at = at - lo;
    let whole = &slice[lo..hi];
    at + word.len() == whole.len() && (at == 0 || matches!(whole.as_bytes()[at - 1], b'.' | b':' | b'#' | b'\\'))
}

/// Whether `word` is a type of the language itself, as `string` in PHP or `str` in Python.
fn builtin_type(lang: sci_uast::Lang, word: &str) -> bool {
    let words: &[&str] = match lang {
        sci_uast::Lang::Rust => &["bool", "char", "str", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "Self"],
        sci_uast::Lang::Go => &["bool", "byte", "string", "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32", "uint64", "uintptr", "float32", "float64", "complex64", "complex128", "rune", "error", "any", "comparable"],
        sci_uast::Lang::C | sci_uast::Lang::Cpp => &["void", "char", "short", "int", "long", "float", "double", "bool", "signed", "unsigned", "size_t", "wchar_t"],
        sci_uast::Lang::CSharp => &["void", "bool", "byte", "sbyte", "short", "ushort", "int", "uint", "long", "ulong", "float", "double", "decimal", "char", "string", "object", "dynamic", "var"],
        sci_uast::Lang::Java => &["boolean", "byte", "short", "int", "long", "float", "double", "char", "void", "var", "String"],
        sci_uast::Lang::Kotlin => &["Boolean", "Byte", "Short", "Int", "Long", "Float", "Double", "Char", "Any", "Unit", "Nothing", "String", "UByte", "UShort", "UInt", "ULong"],
        sci_uast::Lang::Swift => &["Bool", "Int", "Int8", "Int16", "Int32", "Int64", "UInt", "UInt8", "UInt16", "UInt32", "UInt64", "Double", "Float", "String", "Character", "Any", "Void"],
        sci_uast::Lang::TypeScript | sci_uast::Lang::JavaScript => &["string", "number", "boolean", "bigint", "symbol", "object", "any", "unknown", "never", "void", "undefined"],
        sci_uast::Lang::Python => &["str", "int", "float", "bool", "complex", "list", "dict", "set", "frozenset", "tuple", "bytes", "bytearray", "type", "object"],
        sci_uast::Lang::Ruby => &["String", "Integer", "Float", "Numeric", "Array", "Hash", "Symbol", "Object", "Class", "Module", "NilClass", "TrueClass", "FalseClass"],
        sci_uast::Lang::Php => &["string", "int", "float", "bool", "array", "object", "mixed", "void", "null", "false", "true", "callable", "iterable", "self", "parent", "static", "resource", "numeric", "never"],
    };
    words.contains(&word)
}

/// Whether a file of this language may name a foreign function by its name, as a script does.
fn script_lang(lang: sci_uast::Lang) -> bool {
    matches!(lang, sci_uast::Lang::Python | sci_uast::Lang::JavaScript | sci_uast::Lang::TypeScript | sci_uast::Lang::Ruby | sci_uast::Lang::Php)
}

/// `a.b`, `a::b` or `a->b` before the word at `at`, as `a.b`.
fn qualifier_at(text: &str, at: usize) -> String {
    let bytes = text.as_bytes();
    let mut segments: Vec<&str> = Vec::new();
    let mut end = at;
    loop {
        while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
            end -= 1;
        }
        let sep = if end >= 2 && bytes[end - 1] == b':' && bytes[end - 2] == b':' { 2 } else if end >= 2 && bytes[end - 1] == b'>' && bytes[end - 2] == b'-' { 2 } else if end >= 1 && bytes[end - 1] == b'.' { 1 } else { break };
        let mut start = end - sep;
        while start > 0 && matches!(bytes[start - 1], b' ' | b'\t') {
            start -= 1;
        }
        let mut word = start;
        while word > 0 && (bytes[word - 1].is_ascii_alphanumeric() || matches!(bytes[word - 1], b'_' | b'$')) {
            word -= 1;
        }
        if word == start {
            break;
        }
        segments.push(&text[word..start]);
        end = word;
    }
    segments.reverse();
    segments.join(".")
}

/// The last word of a camel-case name: `Controller` of `ThingController`.
fn last_word(name: &str) -> &str {
    let bytes = name.as_bytes();
    let mut start = 0;
    for i in 1..bytes.len() {
        if bytes[i].is_ascii_uppercase() && (bytes[i - 1].is_ascii_lowercase() || bytes[i - 1].is_ascii_digit() || bytes[i - 1].is_ascii_uppercase() && bytes.get(i + 1).is_some_and(|b| b.is_ascii_lowercase())) {
            start = i;
        }
    }
    &name[start..]
}

/// Whether `seg` reads as an instance of `class`: the class name, in small
/// letters or ending a longer name, or the last word of it.
fn instance_like(seg: &str, class: &str) -> bool {
    let seg = seg.to_ascii_lowercase();
    seg.ends_with(&class.to_ascii_lowercase()) || seg == last_word(class).to_ascii_lowercase()
}

/// Scopes around byte `at`, innermost first, the file itself last.
fn scope_chain(decls: &[read::Decl], at: usize) -> Vec<u32> {
    let mut best: Option<usize> = None;
    for (i, d) in decls.iter().enumerate() {
        if (d.span.0 as usize) <= at && at < d.span.1 as usize && best.is_none_or(|b| (d.span.1 - d.span.0) < (decls[b].span.1 - decls[b].span.0)) {
            best = Some(i);
        }
    }
    let mut chain = Vec::new();
    let mut cur = best.map(|i| i as u32);
    while let Some(i) = cur {
        chain.push(i);
        let parent = decls[i as usize].parent;
        if parent == NONE || chain.len() > decls.len() {
            break;
        }
        cur = Some(parent);
    }
    chain.push(NONE);
    chain
}

/// Namespaces of a tree, by span and full name: outer ones first in each name.
fn spaces_of(tree: &sci_uast::Tree) -> Vec<(u32, u32, String)> {
    let found: Vec<(u32, u32, String)> = (0..tree.nodes.len() as u32)
        .filter(|id| tree.node(*id).op == sci_uast::Op::Namespace)
        .map(|id| {
            let node = tree.node(id);
            (node.start, node.end, tree.name(id).replace("::", "."))
        })
        .filter(|(_, _, name)| !name.is_empty())
        .collect();
    found
        .iter()
        .map(|(start, end, _)| {
            let mut part: Vec<(&u32, &u32, &str)> = found
                .iter()
                .filter(|(from, to, _)| from <= start && end <= to)
                .map(|(from, to, name)| (from, to, name.as_str()))
                .collect();
            part.sort_by(|a, b| (*b.1 - *b.0).cmp(&(*a.1 - *a.0)));
            (*start, *end, part.iter().map(|(_, _, name)| *name).collect::<Vec<_>>().join("."))
        })
        .collect()
}

/// A storybook story file, which shows a component without the program.
fn story_file(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.contains(".stories.") || path.contains(".story.") || path.split('/').any(|p| matches!(p, "stories" | "storybook" | ".storybook"))
}

/// Where `word` stands whole in the project, outside its own definition in
/// `own` and outside comments. Lines of code come before lines of prose,
/// settings and data; with `code_only`, only code lines are told. A line
/// that qualifies the word with a type of the project is a naming of the
/// definition under that type, and a line in a scope that declares the word
/// itself is a naming of that one. A place that cannot name it is left out:
/// a type of the language, a key, a word in a backtick title, a local, or
/// code of another language unless a script, a template, a manifest or a
/// setting. A common word in code counts only qualified, imported or
/// declared here. Code and files searched for names are both read, as
/// `unused` reads them. Files in `extra` were left out as
/// other people's code: the word is looked for in them as text, with no
/// scope that declares it. With no `own`, no definition was read: every
/// place in code is told, the defining line, the imports and the calls included.
pub fn named(root: &Path, word: &str, target: &str, own: &str, span: (u32, u32), skip: &HashSet<(String, u32)>, code_only: bool, extra: &[String]) -> io::Result<NamedList> {
    let word = word.trim_end_matches(['!', '?']);
    let target = target.replace("::", ".").trim_start_matches('.').to_owned();
    let mut names = text::names(root)?;
    for path in extra {
        if !names.contains(path) {
            names.push(path.clone());
        }
    }
    let extra: HashSet<&str> = extra.iter().map(String::as_str).collect();
    // Parents of the definitions of this word, project-wide: a qualifier that
    // is one of them names the definition under it, not another.
    // Each file that holds the word is read once, for this and for its places.
    // One too large to be read whole is looked at as text, as others' code is.
    let known: Vec<(Vec<(String, &'static str)>, Option<NamedFile>, Vec<(String, u32)>)> = sci_engine::parallel(&names, |path| {
        let none = (Vec::new(), None, Vec::new());
        if text::opaque(path) || extra.contains(path.as_str()) {
            return none;
        }
        let Some(text) = named_text(root, path).filter(|t| t.len() as u64 <= files::MAX_BYTES && holds(t, word)) else { return none };
        let Some(file) = named_file(path, &text, word) else { return none };
        let space_at = |at: u32| {
            file.spaces
                .iter()
                .filter(|(from, to, _)| *from <= at && at < *to)
                .min_by_key(|(from, to, _)| *to - *from)
                .map(|(_, _, name)| name.clone())
        };
        let paths = file
            .decls
            .iter()
            .filter(|d| d.name.trim_end_matches(['!', '?']) == word)
            .map(|d| {
                // A namespace is no declaration: a word declared in one
                // stands under the namespace's name as well.
                let path = d.path.replace("::", ".");
                let full = match space_at(d.span.0).filter(|_| d.parent == NONE) {
                    Some(space) if !path.starts_with(&format!("{space}.")) => format!("{space}.{path}"),
                    _ => path,
                };
                (full, d.kind)
            })
            .collect();
        let declared = file
            .decls
            .iter()
            .filter(|d| d.name.trim_end_matches(['!', '?']) == word && matches!(d.kind, "constant" | "type" | "class"))
            .map(|d| (path.clone(), d.line))
            .collect();
        (paths, Some(file), declared)
    });
    let (mut parents, mut paths): (HashSet<String>, HashSet<String>) = (HashSet::new(), HashSet::new());
    for (list, _, _) in &known {
        for (path, _) in list {
            if let Some((parent, _)) = path.rsplit_once('.') {
                if !parent.is_empty() {
                    parents.insert(parent.to_owned());
                }
            }
            paths.insert(path.clone());
        }
    }
    // Several bodies of the word, even under one path (`helper` in two files):
    // a place between them may mean either. Promises do not count: a header
    // and its definition are one.
    let bodies = known
        .iter()
        .filter(|(_, file, _)| file.as_ref().is_some_and(|f| f.decls.iter().any(|d| d.name.trim_end_matches(['!', '?']) == word && !d.promise)))
        .count();
    let mut declared: Vec<(String, u32)> = Vec::new();
    for (_, _, list) in &known {
        for place in list {
            if !declared.contains(place) {
                declared.push(place.clone());
            }
        }
    }
    let many = paths.len() > 1 || bodies > 1;
    // Bases of the type asked for, widening through the project, and types written for it:
    // a qualifier that is one of them may name the definition under it.
    let tparent_all = target.rsplit_once('.').map_or("", |(h, _)| h);
    let mut target_kind: Option<&'static str> = None;
    let mut target_lang: Option<sci_uast::Lang> = None;
    for (list, file, _) in &known {
        if let Some((_, kind)) = list.iter().find(|(path, _)| path == &target) {
            target_kind = Some(*kind);
            target_lang = file.as_ref().map(|f| f.lang);
            break;
        }
    }
    if target_lang.is_none() && !own.is_empty() {
        target_lang = named_text(root, own).and_then(|t| sci_langs::lang_of(own, &t));
    }
    let target_is_type = matches!(target_kind, Some("class" | "type"));
    let target_is_func = match target_kind {
        Some(kind) => !matches!(kind, "class" | "type"),
        None => !tparent_all.is_empty(),
    };
    let (mut kin, mut alias_names): (HashSet<String>, HashSet<String>) = (HashSet::new(), HashSet::new());
    let mut bases_of: HashMap<String, Vec<String>> = HashMap::new();
    if !tparent_all.is_empty() {
        let last = |p: &str| p.rsplit('.').next().unwrap_or(p).to_owned();
        let same = |a: &str, b: &str| {
            let (a, b) = (a.replace("::", "."), b.replace("::", "."));
            !a.is_empty() && !b.is_empty() && (a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}")))
        };
        for (_, file, _) in &known {
            let Some(file) = file else { continue };
            for decl in &file.decls {
                if matches!(decl.kind, "class" | "type") {
                    bases_of.entry(last(&decl.name)).or_default().extend(decl.bases.iter().cloned());
                    if decl.kind == "type" && decl.bases.iter().any(|b| same(b, &last(tparent_all))) {
                        alias_names.insert(decl.name.clone());
                        alias_names.insert(last(&decl.path));
                    }
                }
            }
        }
        let mut waiting = vec![last(tparent_all)];
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(name) = waiting.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            for base in bases_of.get(&name).into_iter().flatten() {
                if kin.insert(base.clone()) {
                    waiting.push(base.clone());
                }
            }
        }
    }
    let read: Vec<(&String, &Option<NamedFile>)> = names.iter().zip(known.iter().map(|(_, file, _)| file)).collect();
    let found = sci_engine::parallel(&read, |(path, file)| {
        let path: &String = path;
        let mut out = FileNamed::default();
        if text::opaque(path) {
            return out;
        }
        let Some(text) = named_text(root, path).filter(|t| file.is_some() || holds(t, word)) else { return out };
        // Other people's code may be huge: looked at as text, never parsed.
        let apart = extra.contains(path.as_str());
        let large = text.len() as u64 > files::MAX_BYTES;
        let what = text::what(path, &text);
        let history = what == What::Tells && (path.to_ascii_lowercase().contains("change") || path.to_ascii_lowercase().contains("release"));
        if what == What::Mute || history {
            return out;
        }
        let lang = sci_langs::lang_of(path, &text);
        let comments = lang.filter(|_| !apart).map(|lang| {
            let code = sci_langs::code(path, &text);
            read::comments(lang, &code)
        }).unwrap_or_default();
        let clear = |at: usize| {
            let next = comments.partition_point(|c| c.1 <= at);
            comments.get(next).is_none_or(|c| at < c.0)
        };
        // Code of every kind comes before documents: pages, components,
        // templates and settings are code; documents and what tells are not.
        let lower_path = path.to_ascii_lowercase();
        let is_code = what != What::Tells && ![".md", ".txt", ".rst", ".adoc"].iter().any(|e| lower_path.ends_with(e));
        if code_only && !is_code {
            return out;
        }
        let mut starts = vec![0usize];
        starts.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1));
        let line_of = |at: usize| starts.partition_point(|s| *s <= at) as u32;
        let own_line = (path.as_str() == own).then(|| line_of(span.0 as usize));
        let no_decls: Vec<read::Decl> = Vec::new();
        let decls = file.as_ref().map_or(&no_decls, |f| &f.decls);
        // A string of a test that holds the word says nothing of the method
        // whose line is known: what it holds is not a naming of it.
        let strings: &[(u32, u32)] = file.as_ref().map_or(&[], |f| &f.strings);
        let locals: &[(u32, u32, u32, u32)] = file.as_ref().map_or(&[], |f| &f.locals);
        let refs: &[(u32, u32)] = file.as_ref().map_or(&[], |f| &f.refs);
        let typed: &[read::Typed] = file.as_ref().map_or(&[], |f| &f.typed);
        let made: &[(u32, u32, String, String)] = file.as_ref().map_or(&[], |f| &f.made);
        let type_spans: &[(u32, u32)] = file.as_ref().map_or(&[], |f| &f.types);
        let key_spans: &[(u32, u32)] = file.as_ref().map_or(&[], |f| &f.keys);
        let in_test_string = !target.is_empty() && span != (0, 0) && text::is_test(path);
        let word_decls: Vec<usize> = decls.iter().enumerate().filter(|(_, d)| d.name.trim_end_matches(['!', '?']) == word).map(|(i, _)| i).collect();
        // A line that declares the word, in any file, is not a naming of it.
        let decl_spans: Vec<(u32, u32)> = word_decls.iter().map(|i| decls[*i].span).collect();
        let imports: &[(u32, u32)] = file.as_ref().map_or(&[], |f| &f.imports);
        // Namespaces around a place, by span and full name: a namespace is
        // no declaration, so no decl has it as a parent.
        let spaces: &[(u32, u32, String)] = file.as_ref().map_or(&[], |f| &f.spaces);
        let filters: Vec<(usize, usize)> = workflow(path).then(|| filter_values(&text)).unwrap_or_default();
        let innermost_space = |at: usize| {
            spaces
                .iter()
                .enumerate()
                .filter(|(_, (from, to, _))| (*from as usize) <= at && at < (*to as usize))
                .min_by_key(|(_, (from, to, _))| *to - *from)
                .map(|(i, _)| i)
        };
        // Defined in another file, it is another function of this name:
        // only its own file, or a declaration there, holds this one.
        let target_decl = word_decls.iter().copied().find(|i| {
            let own_file = path.as_str() == own;
            let decl = &decls[*i];
            let path = decl.path.replace("::", ".");
            // A method's path has no package: `A.m` under `package probe`
            // is the target `probe.A.m`.
            let full = match innermost_space(decl.span.0 as usize) {
                Some(sp) if !path.starts_with(&format!("{}.", spaces[sp].2)) => format!("{}.{}", spaces[sp].2, path),
                _ => path,
            };
            full == target && (own_file || decl.promise)
        });
        let tparent = target.rsplit_once('.').map_or("", |(h, _)| h);
        let matches = |parent: &str, q: &str| {
            !parent.is_empty() && !q.is_empty() && (parent == q || parent.ends_with(&format!(".{q}")) || q.ends_with(&format!(".{parent}")))
        };
        // Whether a type stands under another, through the bases of the project.
        let under = |from: &str, ancestor: &str| {
            let mut seen: HashSet<String> = HashSet::new();
            let mut waiting = vec![from.rsplit('.').next().unwrap_or(from).to_owned()];
            while let Some(name) = waiting.pop() {
                if !seen.insert(name.clone()) {
                    continue;
                }
                for base in bases_of.get(&name).into_iter().flatten() {
                    if base.as_str() == ancestor {
                        return true;
                    }
                    waiting.push(base.clone());
                }
            }
            false
        };
        // Names tied to the type asked for in this file: an import or a type written for it.
        let file_aliases: Vec<&str> = file.as_ref().map_or(Vec::new(), |f| {
            f.renamed
                .iter()
                .chain(&f.aliases)
                .filter(|(_, original)| matches(tparent, &original.replace("::", ".")))
                .map(|(alias, _)| alias.as_str())
                .collect()
        });
        let imported_here = {
            let parent_last = tparent.rsplit('.').next().unwrap_or("");
            let stem = text::stem(own);
            file.as_ref().map_or(false, |f| {
                f.imports_named
                    .iter()
                    .any(|t| t.as_str() == word || !parent_last.is_empty() && t.as_str() == parent_last || !stem.is_empty() && t.as_str() == stem)
            })
        };
        let known = !own.is_empty();
        let mut seen: HashSet<u32> = HashSet::new();
        for (at, token) in text::words(&text) {
            if token.trim_end_matches(['!', '?']) != word {
                continue;
            }
            let line = line_of(at);
            let within = |from: u32, to: u32| (from as usize..to as usize).contains(&at);
            if known && ((path.as_str() == own && (within(span.0, span.1) || own_line == Some(line))) || decl_spans.iter().any(|(from, to)| within(*from, *to))) {
                continue;
            }
            // A word of a string is no naming: in a test, never; in code,
            // unless the string is the name, or a path ending in it.
            let mut named_string = false;
            if strings.iter().any(|(from, to)| (*from as usize) <= at && at < (*to as usize)) {
                let named_in = strings
                    .iter()
                    .filter(|(from, to)| (*from as usize) <= at && at < (*to as usize))
                    .any(|(from, to)| names_it(&text[*from as usize..*to as usize], word, at - *from as usize));
                if in_test_string || !named_in {
                    continue;
                }
                named_string = named_in;
            }
            // Bound by a statement here: it is that variable, not the definition.
            if locals.iter().any(|(from, to, scope_from, scope_to)| (*from as usize) <= at && at < (*to as usize) || (*scope_from as usize) <= at && at < (*scope_to as usize)) {
                continue;
            }
            // In a title between backticks the word is part of the title.
            {
                let line_from = starts[line as usize - 1];
                if let Some(open) = text[line_from..at].rfind('`') {
                    if let Some(close) = text[at + word.len()..].find('`') {
                        let end = at + word.len() + close;
                        if !text[at..end].contains('\n') {
                            let title = &text[line_from + open + 1..end];
                            if title.split_whitespace().count() > 1 && title.trim() != word && title.chars().all(|c| c.is_alphanumeric() || c == '_' || c.is_whitespace()) {
                                continue;
                            }
                        }
                    }
                }
            }
            // A type written here names a type, not this function or method.
            if known
                && !target_is_type
                && type_spans.iter().any(|(from, to)| (*from as usize) <= at && at < (*to as usize))
                && (target_is_func || (target_kind.is_none() && lang.is_some_and(|l| builtin_type(l, word))))
            {
                continue;
            }
            // A key of an object, a schema or a type names no function or method.
            if known && target_is_func && key_spans.iter().any(|(from, to)| (*from as usize) <= at && at < (*to as usize)) {
                continue;
            }
            // Code of another language cannot reach it, unless it is a script.
            if known && what == What::Code && lang.is_some_and(|l| target_lang.is_some_and(|t| l.family() != t.family() && !script_lang(l))) {
                continue;
            }
            // A common word in code counts only qualified, imported or declared here.
            if known && what == What::Code && !text::compound(word) {
                let before = text[..at].trim_end();
                let evidence = named_string
                    || target_decl.is_some()
                    || imported_here
                    || refs.iter().any(|(from, to)| (*from as usize) <= at && at < (*to as usize))
                    || before.ends_with('@')
                    || before.ends_with(':')
                    || !qualifier_at(&text, at).is_empty();
                let same_family = lang.is_none_or(|l| target_lang.is_none_or(|t| l.family() == t.family()));
                if !evidence && same_family {
                    continue;
                }
            }
            // Called here (`load()`, `x.load()`): a call, told as one; what it
            // calls is not a naming of this definition.
            if known && is_code && !refs.iter().any(|(from, to)| (*from as usize) <= at && at < (*to as usize)) {
                let after = text[at + token.trim_end_matches(['!', '?']).len()..].trim_start_matches([' ', '\t']);
                let after = after.strip_prefix('!').or_else(|| after.strip_prefix('?')).unwrap_or(after).trim_start_matches([' ', '\t']);
                if after.starts_with('(') {
                    continue;
                }
            }
            // A stored property of the same file, declared with the word after `var`: another definition, not a naming.
            if (path.as_str() == own || large && !own.is_empty()) && text::words(&text[starts[line as usize - 1]..at]).last().is_some_and(|(_, w)| matches!(w, "var" | "let" | "val" | "def" | "func" | "fun" | "function" | "class" | "struct" | "enum" | "interface" | "trait" | "property")) {
                continue;
            }
            // The name of a package, namespace or module declaration.
            if known && declares(&text, starts[line as usize - 1], at) {
                continue;
            }
            // A value of a branch filter of a workflow.
            if known && filters.iter().any(|(from, to)| *from <= at && at < *to) {
                continue;
            }
            if what == What::Tells && !text::compound(word) && !text[..at].ends_with(['`', '.', ':', '>']) {
                continue;
            }
            if !clear(at) || !seen.insert(line) || skip.contains(&(path.clone(), line)) {
                continue;
            }
            if known && imports.iter().any(|(from, to)| *from <= at as u32 && (at as u32) < *to) {
                continue;
            }
            // Qualifier first: under its type, the word is that definition's.
            let qualifier = qualifier_at(&text, at);
            let mut sure: Option<bool> = None;
            if known && !tparent.is_empty() {
                // The type written before the word, from its first capitalised part; the known type of
                // the variable before it, when it stands alone; or the type made in place before it.
                let segments: Vec<&str> = qualifier.split('.').filter(|s| !s.is_empty()).collect();
                let written_q = segments.iter().position(|s| s.chars().next().is_some_and(char::is_uppercase)).map(|i| segments[i..].join("."));
                let var_q = (segments.len() == 1).then(|| read::typed_at(typed, &qualifier, at as u32)).flatten();
                let made_q = made.iter().find(|(from, to, name, _)| (*from as usize) <= at && at < (*to as usize) && name.trim_start_matches('$') == token.trim_start_matches('$').trim_end_matches(['!', '?'])).map(|m| m.3.clone());
                let q = made_q.or(var_q).or(written_q);
                let inside = q.as_deref() == Some("Self")
                    && scope_chain(decls, at).iter().any(|i| {
                        if *i == NONE {
                            return false;
                        }
                        let path = decls[*i as usize].path.replace("::", ".");
                        matches(tparent, &path)
                    });
                let kin_q = q.as_ref().is_some_and(|q| kin.iter().any(|k| matches(k, q) || matches(q, k)));
                let alias_q = q.as_ref().is_some_and(|q| alias_names.contains(q.as_str()) || alias_names.contains(q.rsplit('.').next().unwrap_or(q)) || file_aliases.iter().any(|a| matches(a, q) || matches(q, a)));
                if let Some(q) = &q {
                    if matches(tparent, q) || kin_q || alias_q || q.as_str() == "Self" && inside {
                        sure = Some(true);
                    } else {
                        // Written with another type: `Value::as_str` asked as `ActionKind.as_str`.
                        continue;
                    }
                } else if matches(tparent, &qualifier) {
                    sure = Some(true);
                } else if parents.iter().any(|p| matches(p, &qualifier)) {
                    // Under another module that has one: `b::Cache` beside `a::Cache`.
                    continue;
                }
                // A common method name is written everywhere: `users.create` and
                // `scripts.create` are not this class's method, unless the word
                // before the dot is the class or reads as an instance of it.
                if q.is_none() && sure.is_none() && !text::compound(word) {
                    if let Some(seg) = segments.last() {
                        let plain = seg.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && seg.chars().all(|c| c.is_alphanumeric() || c == '_');
                        let class_last = tparent.rsplit('.').next().unwrap_or(tparent);
                        let is_self_word = matches!(seg.trim_start_matches('$'), "self" | "this" | "cls") || *seg == "Self";
                        if plain && !is_self_word && !instance_like(seg, class_last) {
                            continue;
                        }
                    }
                }
                // `self.x`, `this.x` and `$this->x` name a member of the class around them, or of one over or under it.
                let is_self = segments.len() == 1 && (matches!(segments[0].trim_start_matches('$'), "self" | "this" | "cls") || segments[0] == "Self");
                if is_self && sure.is_none() {
                    let enclosing = scope_chain(decls, at).iter().find_map(|i| {
                        if *i == NONE || !matches!(decls[*i as usize].kind, "class" | "type") {
                            return None;
                        }
                        Some(decls[*i as usize].path.replace("::", "."))
                    });
                    if let Some(enc) = enclosing {
                        let last = tparent.rsplit('.').next().unwrap_or(tparent);
                        if matches(tparent, &enc) || under(&enc, last) && !parents.iter().any(|p| matches(p, &enc)) {
                            sure = Some(true);
                        } else if kin.contains(enc.rsplit('.').next().unwrap_or(enc.as_str())) {
                            sure = Some(false);
                        } else {
                            continue;
                        }
                    }
                }
            }
            let sure = match sure {
                Some(s) => s,
                None if apart => true,
                None if large => !many,
                None if !known => true,
                None => {
                    // The innermost scope around the line that declares the
                    // word decides; none there, and both may be meant. A
                    // namespace is a scope too, after the declarations in it.
                    let mut chain: Vec<(u8, u32)> = scope_chain(decls, at)
                        .into_iter()
                        .map(|scope| if scope == NONE { (2, 0) } else { (0, scope) })
                        .collect();
                    let mut here_spaces: Vec<usize> = spaces
                        .iter()
                        .enumerate()
                        .filter(|(_, (from, to, _))| (*from as usize) <= at && at < (*to as usize))
                        .map(|(i, _)| i)
                        .collect();
                    here_spaces.sort_by_key(|i| spaces[*i].1 - spaces[*i].0);
                    for (pos, sp) in here_spaces.iter().enumerate() {
                        chain.insert(chain.len() - 1 + pos, (1, *sp as u32));
                    }
                    let key_of = |i: usize| -> (u8, u32) {
                        if decls[i].parent != NONE {
                            (0, decls[i].parent)
                        } else if let Some(sp) = innermost_space(decls[i].span.0 as usize) {
                            (1, sp as u32)
                        } else {
                            (2, 0)
                        }
                    };
                    let mut decided: Option<bool> = None;
                    for scope in chain {
                        let here: Vec<usize> = word_decls.iter().copied().filter(|i| key_of(*i) == scope).collect();
                        if !here.is_empty() {
                            decided = Some(target_decl.is_some_and(|t| here.contains(&t)));
                            break;
                        }
                    }
                    match decided {
                        Some(true) => true,
                        Some(false) => continue,
                        None => !(word_decls.iter().any(|i| Some(*i) != target_decl) || many),
                    }
                }
            };
            let from = starts[line as usize - 1];
            let to = text[from..].find('\n').map_or(text.len(), |n| from + n);
            let place = NamedPlace { path: path.clone(), line, text: quoted(&text[from..to], at - from, token), code: is_code, sure, made: false };
            if is_code {
                out.code += 1;
                if out.code_places.len() < 5 {
                    out.code_places.push(place);
                }
            } else {
                out.docs += 1;
                if out.doc_places.len() < 5 {
                    out.doc_places.push(place);
                }
            }
        }
        out
    });
    let (mut code_total, mut doc_total) = (0usize, 0usize);
    for file in &found {
        code_total += file.code;
        doc_total += file.docs;
    }
    let mut code_places: Vec<NamedPlace> = found.iter().flat_map(|f| f.code_places.iter().cloned()).take(5).collect();
    // A `#define` that pastes this name together names it without writing it whole.
    if !own.is_empty() {
        let pasted: Vec<NamedPlace> = sci_engine::parallel(&names, |path| {
            let mut out = Vec::new();
            if text::opaque(path) || extra.contains(path.as_str()) {
                return out;
            }
            let Some(text) = named_text(root, path).filter(|t| t.contains("##")) else { return out };
            if !matches!(sci_langs::lang_of(path, &text), Some(sci_uast::Lang::C | sci_uast::Lang::Cpp)) {
                return out;
            }
            for (before, fixed, line) in text::pastes(&text) {
                let hit = word.len() > fixed.len() && if before { word.starts_with(&fixed) } else { word.ends_with(&fixed) };
                if !hit {
                    continue;
                }
                let raw = text.lines().nth(line as usize - 1).unwrap_or("");
                let at = raw.find(&fixed).unwrap_or(0);
                out.push(NamedPlace { path: path.clone(), line, text: quoted(raw, at, &fixed), code: true, sure: false, made: true });
            }
            out
        })
        .into_iter()
        .flatten()
        .collect();
        for place in pasted {
            if !skip.contains(&(place.path.clone(), place.line)) && !code_places.iter().any(|p| p.path == place.path && p.line == place.line) {
                code_places.push(place);
            }
        }
    }
    let more_code = code_total.saturating_sub(code_places.len());
    if code_only {
        return Ok(NamedList { places: code_places, more: more_code, documents: 0, declared });
    }
    let fill = 5usize.saturating_sub(code_places.len());
    let doc_places: Vec<NamedPlace> = found.iter().flat_map(|f| f.doc_places.iter().cloned()).take(fill).collect();
    let more_docs = doc_total - doc_places.len();
    let mut places = code_places;
    places.extend(doc_places);
    Ok(NamedList { places, more: more_code + more_docs, documents: more_docs, declared })
}

fn study(at: At<'_>, over: &Over, judged: impl Fn(&str) -> bool, ask: impl FnOnce(&mut Work<'_>)) -> io::Result<Report> {
    let root = at.root;
    let mut names = text::names(root)?;
    names.retain(|n| over.get(n).is_none_or(Option::is_some));
    let texts: Vec<Result<Text, Option<Skipped>>> = sci_engine::parallel(&names, |path| {
        if text::opaque(path) {
            return Err(None);
        }
        let text = match over.get(path) {
            Some(text) => text.clone().ok_or(None)?,
            None => match files::text(&root.join(path)) {
                // Its words at least: what it alone uses is used.
                Err(Skipped::TooLarge) if files::code(root, path) => return files::large(&root.join(path)).map(|text| Text { path: path.clone(), what: What::Uses, text }).map_err(|_| Some(Skipped::TooLarge)),
                read => read.map_err(|why| Some(why).filter(|_| files::code(root, path)))?,
            },
        };
        Ok(Text { path: path.clone(), what: text::what(path, &text), text })
    });
    let mut skipped = BTreeMap::<Skipped, Vec<String>>::new();
    for (text, path) in texts.iter().zip(&names) {
        match text {
            Err(Some(why)) => skipped.entry(*why).or_default().push(path.clone()),
            Ok(text) if text.text.len() as u64 > files::MAX_BYTES => skipped.entry(Skipped::TooLarge).or_default().push(path.clone()),
            _ => {}
        }
    }
    let unread = texts.iter().zip(&names).filter(|(t, n)| t.is_err() && !text::opaque(n)).count();
    let mut texts: Vec<Text> = texts.into_iter().flatten().collect();
    let heads = sci_engine::parallel(&texts, |t| (t.what == What::Code).then(|| Head::of(&t.path, &t.text)));
    let notices: HashMap<&str, &str> = texts.iter().filter(|t| theirs::notice(&t.path)).map(|t| (t.path.as_str(), t.text.as_str())).collect();
    let others = Theirs::of(&names, &heads, |n| notices.get(n).map(|t| (*t).to_owned()));
    for t in texts.iter_mut().filter(|t| t.what == What::Code && (!judged(&t.path) || others.holds(&t.path))) {
        t.what = What::Uses;
    }
    let theirs: Vec<String> = texts.iter().filter(|t| t.what == What::Uses && sci_langs::lang_of(&t.path, &t.text).is_some() && (others.holds(&t.path) || files::vendored(&t.path))).map(|t| t.path.clone()).collect();
    let code: Vec<(&str, &str)> = texts.iter().filter(|t| t.what == What::Code).map(|t| (t.path.as_str(), t.text.as_str())).collect();
    let read = |path: &str, text: &str| read::read(path, text).map(Facts::fold);
    let found = match at.cache {
        Some(cache) => Aside::open(cache, "uses").each(&code, read),
        None => sci_engine::parallel(&code, |(path, text)| read(path, text)),
    };
    let mut files: Vec<Facts> = found.into_iter().flatten().collect();
    production(&mut files, &texts);
    link::unfold(&mut files);
    for_tests(&mut files);
    for facts in files.iter_mut().filter(|f| f.lang.is_some_and(|l| matches!(l, sci_uast::Lang::CSharp | sci_uast::Lang::Java | sci_uast::Lang::Kotlin))) {
        // `[Fact]`, `@Test` on a method: the runner finds the class by it.
        let holders: Vec<u32> = facts.decls.iter().filter(|d| d.test && d.member && d.parent != NONE).map(|d| d.parent).collect();
        for holder in holders {
            facts.decls[holder as usize].test = true;
        }
    }
    if texts.iter().any(|t| docs::generates(&t.path, &t.text)) {
        for decl in files.iter_mut().filter(|f| f.lang.map(sci_uast::Lang::family) == Some(sci_uast::Lang::TypeScript)).flat_map(|f| &mut f.decls).filter(|d| !d.also.is_empty()) {
            decl.root.get_or_insert_with(|| "a document of GraphQL that a generator reads".into());
        }
    }
    apple::called(&mut files);
    let mut outside = outside(&texts, &files);
    for t in &texts {
        outside.engines.add(&t.path, &t.text);
    }
    outside.modules = texts.iter().filter(|t| text::file_name(&t.path) == "go.mod").filter_map(|t| t.text.lines().find_map(|l| l.strip_prefix("module "))).map(|m| m.trim().to_owned()).collect();
    let told: HashMap<String, String> = texts.iter().filter(|t| packages::tells(&t.path)).map(|t| (t.path.clone(), t.text.clone())).collect();
    let installed: HashSet<&String> = texts.iter().flat_map(|t| packages::installed(&t.path, &t.text, &packages::Sources { paths: &names, texts: &told })).collect();
    outside.installed = files.iter().filter(|f| installed.contains(&f.path)).flat_map(|f| f.decls.iter().map(|d| d.name.clone())).collect();
    outside.shipped = shipped::Shipped::of(&packages::Sources { paths: &names, texts: &told });
    let manifests: Vec<(&str, &str)> = texts.iter().filter(|t| text::file_name(&t.path) == "package.json").map(|t| (t.path.as_str(), t.text.as_str())).collect();
    let opened = entries::opened(&manifests, &names);
    let picked = kept::picked(&texts);
    let folders = kept::told_folders(&texts);
    for facts in &mut files {
        facts.opened = opened.contains(facts.path.as_str()) || picked.contains(&facts.path) || folders.iter().any(|f| facts.path.starts_with(f.as_str()));
    }
    let libraries = packages::libraries(&packages::Sources { paths: &names, texts: &told });
    let graph = Graph::new(&files, &outside, &libraries);
    let mut work = Work { graph: &graph, files: &files, texts: &texts, outside: &outside, found: Vec::new(), offered: 0, testing: false };
    ask(&mut work);
    let (mut found, offered) = (work.found, work.offered);
    // Their list of packages is theirs too.
    found.retain(|f| !others.holds(&f.path));
    let mut other: BTreeMap<String, usize> = BTreeMap::new();
    for t in &texts {
        let lang = script::other(&t.path).or_else(|| match script::asked(&t.text).filter(|_| sci_langs::unsure(&t.path)) {
            Some(script::Asked::Other(lang)) => Some(lang),
            _ => None,
        });
        if let Some(lang) = lang.filter(|_| !files::foreign(root, &t.path)) {
            *other.entry(lang.to_owned()).or_default() += 1;
        }
    }
    let code_like = texts.iter().filter(|t| t.what == What::Code).count() + other.values().sum::<usize>();
    let unknown = texts.iter().filter(|t| !files::foreign(root, &t.path)).filter_map(|t| files::unknown_end(&t.path));
    files::add_unknown(&mut other, unknown, code_like);
    let judged: HashSet<&str> = texts.iter().filter(|t| t.what == What::Code).map(|t| t.path.as_str()).collect();
    let broken = files.iter().filter(|f| f.unsound && f.limit.is_empty() && judged.contains(f.path.as_str())).map(|f| f.path.as_str());
    let limited = files.iter().filter(|f| f.unsound && !f.limit.is_empty() && judged.contains(f.path.as_str())).map(|f| (f.path.as_str(), f.limit.as_str()));
    let not_read = files::unread(&other, &skipped, broken, limited);
    Ok(Report { found, files_read: files.len(), files_searched: texts.len(), files_unread: unread, theirs, not_read, lines_read: files.iter().map(|f| u64::from(f.lines)).sum(), libraries, offered, held_back: BTreeMap::new() })
}

impl Finding {
    /// One line of a file, for the tests of who shows them.
    #[doc(hidden)]
    #[must_use]
    pub fn named(path: &str, line: u32, name: &str, group: &'static str) -> Self {
        Self {
            path: path.into(),
            line,
            end: line,
            name: name.into(),
            kind: "function",
            group,
            lines: 1,
            total: 1,
            safe: true,
            why: String::new(),
            check: Vec::new(),
            falls_with: Vec::new(),
            used_by: None,
            id: None,
            file: None,
            children: Vec::new(),
            tested: false,
            loaders: Vec::new(),
            spans: Vec::new(),
            risky: false,
            others: 0,
            offers: Vec::new(),
            tests: Vec::new(),
        }
    }
}

impl Report {
    /// Only what passed the last gate; the rest is counted.
    #[must_use]
    pub fn short(mut self) -> Self {
        for finding in self.found.iter().filter(|f| !gate::SHOWN.contains(&f.group)) {
            *self.held_back.entry(finding.group).or_default() += 1;
        }
        self.found.retain(|f| gate::SHOWN.contains(&f.group));
        self
    }

    fn sorted(mut self, under: &str) -> Self {
        if !under.is_empty() {
            self.found.retain(|f| Path::new(&f.path).starts_with(under));
            self.theirs.retain(|p| Path::new(p).starts_with(under));
        }
        let rank = |f: &Finding| match f.group {
            "unused" => 0,
            "local_export" => 1,
            "small" => 2,
            "chain" => 2,
            "doubtful" => 3,
            "test_only" => 4,
            "dependency" => 5,
            "parameter" => 6,
            _ => 7,
        };
        self.found.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.total.cmp(&a.total)).then_with(|| (&a.path, a.line, &a.name).cmp(&(&b.path, b.line, &b.name))));
        self
    }
}

/// `#[cfg(test)] mod help;`: the file `help.rs` is a test, and all below it.
fn for_tests(files: &mut [Facts]) {
    let places = declared(files, |f| &f.test_mods);
    for facts in files.iter_mut().filter(|f| under(&places, &f.path)) {
        facts.test = true;
        facts.decls.iter_mut().for_each(|d| d.test = true);
        facts.uses.iter_mut().for_each(|u| u.test = true);
    }
}

/// Where the modules are that one of `files` declares, by the list `mods` gives.
fn declared(files: &[Facts], mods: impl Fn(&Facts) -> &[String]) -> Vec<String> {
    let mut places = Vec::new();
    for facts in files.iter().filter(|f| !mods(f).is_empty()) {
        let folder = text::folder(&facts.path);
        let stem = text::stem(&facts.path);
        let base = if matches!(stem, "mod" | "lib" | "main") { folder.to_owned() } else { format!("{folder}/{stem}") };
        places.extend(mods(facts).iter().map(|m| format!("{base}/{m}")));
    }
    places
}

fn under(places: &[String], path: &str) -> bool {
    places.iter().any(|p| path.strip_prefix(p.trim_start_matches('/')).is_some_and(|r| r == ".rs" || r.starts_with('/')))
}

/// `mod connect_test;` without `#[cfg(test)]`: production, though its name says test.
/// It is read again as such: what it marks as a test itself stays one.
fn production(files: &mut [Facts], texts: &[Text]) {
    let (test, plain) = (declared(files, |f| &f.test_mods), declared(files, |f| &f.prod_mods));
    // The file itself, not what is below it: that has its own declaration.
    let named = |path: &str| plain.iter().any(|p| path.strip_prefix(p.trim_start_matches('/')).is_some_and(|r| matches!(r, ".rs" | "/mod.rs")));
    for facts in files.iter_mut().filter(|f| f.lang == Some(sci_uast::Lang::Rust) && f.test && named(&f.path) && !under(&test, &f.path) && !in_crate_tests(&f.path)) {
        let again = texts.iter().find(|t| t.path == facts.path).and_then(|t| read::read_as(&t.path, &t.text, false));
        if let Some(again) = again {
            *facts = again.fold();
        }
    }
}

/// Under the `tests/` folder of a crate, at its root: `tests/a.rs`, `crates/a/tests/a.rs`.
fn in_crate_tests(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    parts.iter().enumerate().any(|(i, p)| *p == "tests" && (i == 0 || parts[i - 1] != "src"))
}

/// Names of the code that stand in what is not code.
fn outside(texts: &[Text], files: &[Facts]) -> Outside {
    let mut wanted: HashSet<&str> = HashSet::new();
    for facts in files {
        for decl in &facts.decls {
            wanted.insert(decl.name.trim_start_matches('$'));
            wanted.extend(decl.also.iter().map(String::as_str));
        }
        wanted.insert(text::stem(&facts.path));
        wanted.insert(text::folder(&facts.path).rsplit('/').next().unwrap_or(""));
    }
    let found = sci_engine::parallel(texts, |t| {
        let mut out: BTreeMap<&str, usize> = BTreeMap::new();
        if matches!(t.what, What::Uses | What::Tells) {
            // In a large file of data, a plain word is a word.
            let data = t.text.len() > 200_000 && t.text.len() as u64 <= files::MAX_BYTES;
            for (at, word) in text::words(&t.text) {
                for word in [word, word.trim_end_matches(['!', '?'])] {
                    if wanted.contains(word) && (!data || text::compound(word)) {
                        out.entry(word).or_insert(at);
                    }
                }
            }
        }
        // In the order of the text: its lines are counted once.
        let mut out: Vec<(&str, usize)> = out.into_iter().collect();
        out.sort_unstable_by_key(|(_, at)| *at);
        let (mut line, mut from) = (1, 0);
        out.into_iter().map(|(w, at)| {
            line += t.text.as_bytes()[from..at].iter().filter(|b| **b == b'\n').count() as u32;
            from = at;
            (w.to_owned(), line)
        }).collect::<Vec<_>>()
    });
    let mut out = Outside::default();
    for t in texts {
        let words = match t.what {
            What::Tells if docs::guides(&t.path) => docs::examples(&t.text),
            What::Code => docs::tested(&t.path, &t.text),
            _ => continue,
        };
        for (word, at) in words.into_iter().filter(|w| wanted.contains(w.0)) {
            if !out.shown.contains_key(word) {
                out.shown.insert(word.to_owned(), (t.path.clone(), t.text[..at].bytes().filter(|b| *b == b'\n').count() as u32 + 1));
            }
        }
    }
    for (t, words) in texts.iter().zip(found) {
        let map = if t.what == What::Uses { &mut out.used } else { &mut out.told };
        for (word, line) in words {
            map.entry(word).or_insert_with(|| (t.path.clone(), line));
        }
    }
    out
}

struct Work<'a> {
    graph: &'a Graph<'a>,
    files: &'a [Facts],
    texts: &'a [Text],
    outside: &'a Outside,
    found: Vec<Finding>,
    offered: usize,
    /// Say which tests would go with what they alone use.
    testing: bool,
}

impl Work<'_> {
    fn place(&self, id: Id) -> String {
        format!("{}:{} {}", self.graph.file(id).path, self.graph.decl(id).line, self.graph.decl(id).path)
    }

    /// Whether `from` is `id` itself, or in the declaration around it.
    fn within_decl(&self, id: Id, from: &Holder) -> bool {
        let decl = self.graph.decl(id);
        let mut at = match from {
            Holder::Decl(d) => Some(*d),
            Holder::File(_) => None,
        };
        while let Some(d) = at {
            if d == id || self.graph.decls[d].0 == self.graph.decls[id].0 && self.graph.decl(d).path == decl.path {
                return true;
            }
            at = self.graph.above(d);
        }
        false
    }

    /// Whether `from` only shows what it names: a preview, or a story.
    fn preview_of(&self, from: &Holder) -> bool {
        match from {
            Holder::Decl(d) => {
                let mut at = Some(*d);
                while let Some(x) = at {
                    let held = self.graph.decl(x);
                    if held.preview || held.bases.iter().any(|b| b == "PreviewProvider") {
                        return true;
                    }
                    at = self.graph.above(x);
                }
                story_file(&self.files[self.graph.decls[*d].0].path)
            }
            Holder::File(f) => {
                let facts = &self.files[*f];
                story_file(&facts.path) || !facts.test && !facts.previews.is_empty()
            }
        }
    }

    /// Where a declaration is written, with the lines that only announce it.
    fn spans(&self, id: Id) -> Vec<(String, u32, u32)> {
        let decl = self.graph.decl(id);
        let family = |d: Id| self.graph.file(d).lang.map(sci_uast::Lang::family);
        // The same class, though the definition says its namespaces and the header does not: `Outer::Inner::Greeter::appendSuffix` and `Greeter::appendSuffix` in `namespace Outer::Inner`.
        let announces = |d: &Id| {
            if *d == id || !self.graph.decl(*d).promise || family(*d) != family(id) {
                return false;
            }
            let other = self.graph.decl(*d);
            other.path == decl.path
                || other.name == decl.name
                    && match (self.graph.above(id), self.graph.above(*d)) {
                        (Some(a), Some(b)) => a == b,
                        (None, None) => self.graph.namespace_owner(id),
                        _ => false,
                    }
        };
        std::iter::once(id).chain(self.graph.named(&decl.name).filter(announces)).map(|d| (self.graph.file(d).path.clone(), self.graph.decl(d).span.0, self.graph.decl(d).span.1)).collect()
    }

    /// The word the language writes for this declaration: `struct`, `enum`, `protocol` or `actor` in Swift, `property` for its computed one.
    fn spoken_kind(&self, id: Id, decl: &read::Decl, text: &str) -> &'static str {
        if self.graph.file(id).lang != Some(sci_uast::Lang::Swift) {
            return decl.kind;
        }
        if decl.kind == "function" && decl.accessor && decl.name != "subscript" {
            return "property";
        }
        if !matches!(decl.kind, "class" | "type") {
            return decl.kind;
        }
        let span = text.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or("");
        let words: Vec<&str> = text::words(span).map(|(_, w)| w).collect();
        if let Some(at) = words.iter().position(|w| *w == decl.name.as_str()) {
            for word in words[..at].iter().rev() {
                let kind = match *word {
                    "struct" => "struct",
                    "enum" => "enum",
                    "protocol" => "protocol",
                    "actor" => "actor",
                    "class" => "class",
                    _ => continue,
                };
                return kind;
            }
        }
        decl.kind
    }

    /// The test that this is a part of, and what it names of the project.
    /// Declarations worth an answer of their own.
    fn told(&self, id: Id) -> bool {
        let decl = self.graph.decl(id);
        let header = matches!(self.graph.file(id).path.rsplit('.').next(), Some("h" | "hpp" | "hh" | "hxx" | "pyi"));
        // Members of a type are its form, not code; a header lists what exists.
        let for_tests = decl.name.starts_with("__") || ["ForTest", "_for_test", "ForTesting", "_test_", "Testing"].iter().any(|m| decl.name.contains(m));
        self.graph.file(id).lang.is_some_and(read::known)
            && !decl.test
            // A `.pyi` says the types of code that stands elsewhere.
            && !self.graph.file(id).path.ends_with(".pyi")
            && !for_tests
            && !decl.promise
            && decl.name.len() > 1
            && !(decl.member && self.graph.file(id).lang.map(sci_uast::Lang::family) == Some(sci_uast::Lang::TypeScript) && self.graph.above(id).is_some_and(|a| self.graph.decl(a).kind == "type"))
            && !(header && (matches!(decl.kind, "constant" | "type" | "macro") || decl.kind == "class" && self.graph.file(id).path.ends_with(".h")))
            && !(decl.name == "default")
    }

    fn code(&mut self) {
        let graph = self.graph;
        let (production, all) = std::thread::scope(|threads| {
            let all = threads.spawn(|| graph.alive(true));
            (graph.alive(false), all.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
        });
        let count = self.graph.decls.len();
        let suites = self.testing.then(|| suites::Suites::new(self.graph, self.files, &production.decls));
        // Whole files first: what they hold falls with them.
        let mut whole = vec![false; self.files.len()];
        for (f, facts) in self.files.iter().enumerate() {
            whole[f] = !facts.test && facts.lang.is_some_and(read::binds) && !production.files[f] && !facts.decls.is_empty() && self.graph.held(f).all(|id| !production.decls[id]);
        }
        // The files that load each one: who they are is asked of those that fall whole, whether there are any of the rest.
        let mut loaders: Vec<Vec<usize>> = vec![Vec::new(); self.files.len()];
        let mut loaded = vec![false; self.files.len()];
        // What a name of a module leads to, and the first file that says it: after a second one it tells nothing new.
        let mut modules: HashMap<(How, Option<sci_uast::Lang>, &str), (Vec<usize>, usize)> = HashMap::new();
        for (g, facts) in self.files.iter().enumerate() {
            for used in facts.uses.iter().filter(|u| matches!(u.how, How::Module | How::Default | How::All)) {
                let key = (used.how, facts.lang.map(sci_uast::Lang::family), used.word.as_str());
                let (files, first) = modules.entry(key).or_insert_with(|| (self.graph.targets(g, used).1, g));
                for f in files.iter().copied().filter(|f| *f != g) {
                    loaded[f] = true;
                    if whole[f] && loaders[f].last() != Some(&g) {
                        loaders[f].push(g);
                    }
                }
                if *first != g {
                    files.retain(|f| whole[*f]);
                }
            }
        }
        // Names offered again and imports without use, by name.
        let mut again: HashMap<&str, Vec<(usize, u32)>> = HashMap::new();
        let mut idle: HashMap<&str, usize> = HashMap::new();
        for (f, facts) in self.files.iter().enumerate() {
            for (name, line) in &facts.again {
                again.entry(name).or_default().push((f, *line));
            }
            for used in facts.uses.iter().filter(|u| u.how == How::Idle) {
                idle.entry(&used.word).or_insert(f);
            }
        }
        // The files whose comments hold each name.
        let mut notes: HashMap<&str, Vec<usize>> = HashMap::new();
        for (f, facts) in self.files.iter().enumerate() {
            for name in facts.noted.keys() {
                notes.entry(name).or_default().push(f);
            }
        }
        let dead: HashSet<Id> = (0..count).filter(|id| !production.decls[*id] && self.told(*id)).collect();
        let named = self.graph.named_from(&dead);
        // A file only a preview reaches is told by what it reaches, not as
        // a whole file that tests load.
        for id in dead.iter().copied().collect::<Vec<_>>() {
            let file = self.graph.decls[id].0;
            if !whole[file] || !all.decls[id] {
                continue;
            }
            let mut previewed = false;
            let mut other = false;
            for (from, test, how) in named.of(id).into_iter().filter(|u| !self.within_decl(id, &u.0)) {
                if matches!(how, How::Folder | How::All) {
                    continue;
                }
                let is_test = match &from {
                    Holder::Decl(d) => self.graph.file(*d).test || self.graph.decl(*d).test,
                    Holder::File(f) => self.files[*f].test,
                };
                if is_test || test {
                    if self.preview_of(&from) {
                        previewed = true;
                    } else {
                        other = true;
                    }
                } else {
                    other = true;
                }
            }
            if previewed && !other {
                whole[file] = false;
            }
        }
        for (f, facts) in self.files.iter().enumerate().filter(|(f, _)| whole[*f]) {
            let tested = all.files[f];
            let holds: Vec<String> = facts.decls.iter().filter(|d| d.parent == NONE && d.name != "default").map(|d| d.path.clone()).collect();
            let from: Vec<&Facts> = loaders[f].iter().map(|g| &self.files[*g]).collect();
            let why = match from.first() {
                None => format!("no file loads it and nothing outside names what it holds, in {} file{}", self.texts.len(), if self.texts.len() == 1 { "" } else { "s" }),
                Some(other) if tested => format!("only tests load it: {}", other.path),
                Some(other) => format!("only dead code loads it: {}", other.path),
            };
            let mut check = Vec::new();
            if let Some((path, line)) = self.outside.told.get(text::stem(&facts.path)).filter(|_| text::compound(text::stem(&facts.path))) {
                check.push(format!("{path}:{line} speaks of it"));
            }
            let used_by = from.iter().find(|o| !o.test).map(|o| o.path.clone());
            self.found.push(Finding {
                path: facts.path.clone(),
                line: 1,
                end: facts.lines,
                name: text::file_name(&facts.path).to_owned(),
                kind: "file",
                group: if tested { "test_only" } else { "unused" },
                lines: facts.lines,
                total: 0,
                safe: check.is_empty() && !tested && from.is_empty(),
                why,
                check,
                falls_with: holds,
                used_by,
                id: None,
                file: Some(f),
                children: Vec::new(),
                loaders: loaders[f].clone(),
                tested: false,
                spans: Vec::new(),
                risky: false,
                others: 0,
                offers: Vec::new(),
                tests: suites.as_ref().filter(|_| tested).map(|s| s.of_file(f, &loaders[f])).unwrap_or_default(),
            });
        }
        let mut members: HashMap<Id, Vec<Id>> = HashMap::new();
        for id in 0..count {
            if let Some(class) = self.graph.above(id) {
                members.entry(class).or_default().push(id);
            }
        }
        let mut order: Vec<Id> = dead.iter().copied().collect();
        order.sort_unstable();
        // Who is used by dead code only, and by which.
        let folded = |id: Id| -> bool { whole[self.graph.decls[id].0] || self.graph.above(id).is_some_and(|a| !production.decls[a] && self.told(a)) };
        let mut falls: HashMap<Id, Vec<Id>> = HashMap::new();
        let mut falls_with_file: HashMap<usize, Vec<Id>> = HashMap::new();
        // The first of each name in a file, and its other forms: `Snap(a)`, `Snap(a, b)`.
        let mut first: HashMap<(usize, &str), Id> = HashMap::new();
        let mut forms: HashMap<Id, Vec<Id>> = HashMap::new();
        let mut ready: Vec<(Id, Finding)> = Vec::new();
        const READS: &str = " reads this file as text";
        let by_path: HashMap<&str, &str> = self.texts.iter().map(|t| (t.path.as_str(), t.text.as_str())).collect();
        // Python imports of a file, read once: whether they lead to a file.
        let all_names: HashSet<String> = self.texts.iter().map(|t| t.path.clone()).collect();
        let mut stems: HashMap<String, usize> = HashMap::new();
        for path in &all_names {
            if path.ends_with(".py") || path.ends_with(".pyi") {
                *stems.entry(text::stem(path).to_owned()).or_default() += 1;
            }
        }
        let mut py_imports: HashMap<usize, Vec<(String, Vec<String>, u32)>> = HashMap::new();
        // The words of each test that reads a source file as text.
        let mut said: HashMap<usize, HashSet<&str>> = HashMap::new();
        for id in order {
            let (decl, facts) = (self.graph.decl(id), self.graph.file(id));
            // What is called from outside falls with its class, which a header may keep.
            if folded(id) || self.graph.roots[id].is_some() {
                continue;
            }
            let same = *first.entry((self.graph.decls[id].0, decl.path.as_str())).or_insert(id);
            if same != id {
                forms.entry(same).or_default().push(id);
                continue;
            }
            let uses = named.of(id);
            let reached = all.decls[id];
            let mut callers = Vec::new();
            let mut tests = Vec::new();
            let mut previews = Vec::new();
            let mut testers: Vec<Holder> = Vec::new();
            // A preview, or a story, shows it without the program or its tests: not the same telling.
            let mut check = Vec::new();
            for (from, test, how) in uses.iter().filter(|u| !self.within_decl(id, &u.0)) {
                let (path, is_test) = match from {
                    Holder::Decl(d) => (self.place(*d), self.graph.file(*d).test || self.graph.decl(*d).test),
                    Holder::File(f) => (self.files[*f].path.clone(), self.files[*f].test),
                };
                if matches!(how, How::Folder | How::All) {
                    // `import.meta.glob("../src/**")` reads the text of all: it tells nothing.
                    if (is_test || *test) && *how == How::All {
                        let holder = match from {
                            Holder::Decl(d) => self.graph.decls[*d].0,
                            Holder::File(f) => *f,
                        };
                        // In Python, only an import that really leads to
                        // this file takes all of it, at the line of the import.
                        let mut at_line = None;
                        let mut takes = true;
                        if self.files[holder].lang == Some(sci_uast::Lang::Python) {
                            let holder_path = self.files[holder].path.clone();
                            let holder_text = by_path.get(holder_path.as_str()).copied().unwrap_or("");
                            let imports = py_imports.entry(holder).or_insert_with(|| python_imports(&holder_path, holder_text));
                            at_line = python_leads(&holder_path, imports, &facts.path, &all_names, &stems);
                            takes = at_line.is_some();
                        }
                        if takes {
                            match (at_line, from) {
                                (Some(line), Holder::Decl(d)) => check.push(format!("{}:{} {} takes all of its file", self.files[holder].path, line, self.graph.decl(*d).path)),
                                (Some(line), Holder::File(_)) => check.push(format!("{}:{} takes all of its file", self.files[holder].path, line)),
                                _ => check.push(format!("{path} takes all of its file")),
                            }
                        }
                    }
                    continue;
                }
                if *how == How::Path && (is_test || *test) {
                    // A test that reads this file as text reaches only a function it names in its own text.
                    let holder = match from {
                        Holder::Decl(d) => self.graph.decls[*d].0,
                        Holder::File(f) => *f,
                    };
                    let holder_path = &self.files[holder].path;
                    let holder_text = by_path.get(holder_path.as_str()).copied().unwrap_or("");
                    let name = decl.name.trim_end_matches(['!', '?']);
                    if !said.entry(holder).or_insert_with(|| text::words(holder_text).map(|(_, w)| w.trim_end_matches(['!', '?'])).collect()).contains(name) {
                        if !check.iter().any(|c: &String| c.ends_with(READS)) {
                            let fallback = match from {
                                Holder::Decl(d) => self.graph.decl(*d).line,
                                Holder::File(_) => 1,
                            };
                            let at = holder_text.find(facts.path.as_str()).map_or(fallback, |at| holder_text[..at].bytes().filter(|b| *b == b'\n').count() as u32 + 1);
                            check.push(format!("{holder_path}:{at}{READS}"));
                        }
                        continue;
                    }
                }
                if is_test || *test {
                    if self.preview_of(from) {
                        previews.push(path);
                    } else {
                        tests.push(path);
                        if reached {
                            testers.push(*from);
                        }
                    }
                } else { callers.push((path, *from));
                }
            }
            let family = |f: usize| self.files[f].lang.map(sci_uast::Lang::family) == facts.lang.map(sci_uast::Lang::family);
            let own = self.graph.decls[id].0;
            for (f, line) in again.get(decl.name.as_str()).into_iter().flatten().filter(|(f, _)| *f == own || decl.public && family(*f)) {
                check.push(format!("offered again by {}:{line}", self.files[*f].path));
            }
            if let Some(f) = idle.get(decl.name.as_str()).filter(|f| decl.public && family(**f)) {
                check.push(format!("imported without use by {}", self.files[*f].path));
            }
            if let Some((path, line)) = self.outside.told.get(&decl.name).filter(|_| text::compound(&decl.name)) {
                check.push(format!("{path}:{line} speaks of it"));
            }
            let noted = |f: &&Facts| text::compound(&decl.name) && f.noted.get(&decl.name).is_some_and(|line| f.path != facts.path || *line + 40 < decl.lines.0 || *line > decl.lines.1);
            if let Some(other) = notes.get(decl.name.as_str()).into_iter().flatten().map(|f| &self.files[*f]).find(noted) {
                check.push(format!("{}:{} speaks of it in a comment", other.path, other.noted[&decl.name]));
            }
            if decl.effect {
                check.push("its value is made by a call, which may do more".into());
            }
            // Hidden by `private`, a base cannot call it by name; `internal`
            // (or `protected`) it may. A private one stays doubtful all the
            // same: some frameworks call even a private method by its name.
            let written = self.texts.iter().find(|t| t.path == facts.path).map_or("", |t| t.text.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or(""));
            let before = written.split_once(decl.name.as_str()).map_or(written, |(a, _)| a);
            let hidden = facts.lang == Some(sci_uast::Lang::CSharp) && decl.member && decl.kind == "function" && !decl.public;
            let base = self.graph.above(id).filter(|_| hidden).and_then(|class| self.graph.foreign(class));
            if let Some(base) = &base {
                // `private`, or no word of access at all (the class default).
                let words: Vec<&str> = text::words(before).map(|(_, w)| w).collect();
                if words.contains(&"private") || !words.iter().any(|w| matches!(*w, "internal" | "protected" | "public")) {
                    check.push(format!("{base}, the base of its class, is not here: some frameworks call even a private method by its name"));
                } else {
                    check.push(format!("{base}, the base of its class, is not here: it may call it by its name"));
                }
            }
            let risky = base.is_some() || decl.effect || check.iter().any(|c| c.starts_with("imported without use"));
            check.dedup();
            // A test that takes a whole file says nothing of what is in it.
            let tested = reached && !(tests.is_empty() && callers.is_empty());
            // A use in a macro with a block stands in its own file, not by tests: it speaks before them, though tests reach it too.
            let previewed = reached && callers.is_empty() && !previews.is_empty();
            tests.sort();
            tests.dedup();
            previews.sort();
            previews.dedup();
            let names = if decl.reach == read::Reach::File || decl.reach == read::Reach::Around { "nothing in its file names it".to_owned() } else { format!("nothing in {} file{} names it", self.texts.len(), if self.texts.len() == 1 { "" } else { "s" }) };
            let why = match (callers.first(), tests.first()) {
                (_, _) if previewed => format!("only a preview reaches it: {}{}", previews[0], more(previews.len())),
                (_, Some(test)) if tested => format!("only tests reach it: {test}{}", more(tests.len())),
                (Some((caller, _)), _) => format!("only dead code names it: {caller}{}", more(callers.len())),
                (None, Some(test)) => format!("only tests that do not run name it: {test}"),
                (None, None) => names,
            };
            let used_by = callers.first().map(|c| c.0.clone());
            for (_, from) in &callers {
                // The answer that speaks of this caller: its file, its class or itself.
                let (file, mut at) = match from {
                    Holder::Decl(d) => (self.graph.decls[*d].0, *d),
                    Holder::File(f) => (*f, usize::MAX),
                };
                if whole[file] {
                    falls_with_file.entry(file).or_default().push(id);
                } else if at != usize::MAX {
                    while let Some(a) = self.graph.above(at).filter(|a| !production.decls[*a]) {
                        at = a;
                    }
                    falls.entry(at).or_default().push(id);
                }
            }
            // Its constructor is no second thing to tell: it stands in its name.
            let ctor = format!("{}.{}", decl.path, decl.path.rsplit(['.', ':']).next().unwrap_or(&decl.path));
            let holds: Vec<String> = members.get(&id).filter(|_| decl.kind == "class").into_iter().flatten().filter(|m| { let d = self.graph.decl(**m); !(d.kind == "function" && d.path.as_str() == ctor.as_str()) }).map(|m| self.graph.decl(*m).path.clone()).collect();
            let spans = self.spans(id);
            // An out-of-line definition with no declaration here: cutting it alone would leave what announces it, or break what calls it.
            let missing = facts.lang == Some(sci_uast::Lang::Cpp) && decl.kind == "function" && decl.member && decl.parent == NONE && !decl.promise && spans.len() == 1;
            if missing {
                check.push(gate::UNDECLARED.to_owned());
            }
            let kind = self.spoken_kind(id, decl, by_path.get(facts.path.as_str()).copied().unwrap_or(""));
            let never = decl.never;
            let mut finding = Finding {
                path: facts.path.clone(),
                line: decl.lines.0,
                end: decl.lines.1,
                name: decl.path.clone(),
                kind,
                group: if previewed { "doubtful" } else if tested { "test_only" } else { "unused" },
                lines: decl.lines.1 + 1 - decl.lines.0,
                total: 0,
                safe: !tested && !previewed && check.is_empty() && callers.is_empty() && tests.is_empty() && previews.is_empty(),
                why,
                check,
                falls_with: holds,
                used_by,
                id: Some(id),
                file: None,
                children: Vec::new(),
                loaders: Vec::new(),
                tested: false,
                spans,
                risky,
                others: 0,
                offers: Vec::new(),
                tests: suites.as_ref().map(|s| s.of(testers)).unwrap_or_default(),
            };
            if never {
                (finding.group, finding.safe) = ("doubtful", false);
                finding.why = "never compiled (`#if 0`)".into();
            }
            ready.push((id, finding));
        }
        for (id, mut finding) in ready {
            finding.children = falls.remove(&id).unwrap_or_default();
            finding.total = finding.lines;
            for form in forms.remove(&id).unwrap_or_default() {
                finding.children.extend(falls.remove(&form).unwrap_or_default());
                let decl = self.graph.decl(form);
                finding.total += decl.lines.1 + 1 - decl.lines.0;
                finding.falls_with.push(self.place(form));
                finding.spans.extend(self.spans(form));
            }
            self.found.push(finding);
        }
        for finding in self.found.iter_mut().filter(|f| f.id.is_none()) {
            finding.children = finding.file.and_then(|f| falls_with_file.remove(&f)).unwrap_or_default();
        }
        for finding in &mut self.found {
            finding.tested = finding.group == "test_only";
        }
        self.offers(&production.decls);
        for finding in self.found.iter_mut().filter(|f| f.total == 0) {
            finding.total = finding.lines;
        }
        let others: HashMap<Id, Vec<String>> = self
            .found
            .iter()
            .filter_map(|f| f.id)
            .filter(|id| self.graph.decl(*id).member || self.graph.decl(*id).kind == "class" || self.graph.file(*id).lang == Some(sci_uast::Lang::Go))
            .filter_map(|id| Some((id, frames::reached_as(self.graph.file(id).lang?, &self.graph.decl(id).name))))
            .collect();
        let surely: HashSet<Id> = self.found.iter().filter_map(|f| f.id).filter(|&id| named.surely(id)).collect();
        gate::Gate::new(self.graph, self.texts, &self.found, &others, &production.decls, surely, &loaded).sort(&mut self.found);
        self.parameters(&production.decls);
    }

    /// Exports that only their own file uses, and public names of a library
    /// that nothing here uses.
    fn offers(&mut self, alive: &[bool]) {
        let mut wanted: HashSet<Id> = HashSet::new();
        let mut offers = Vec::new();
        for id in 0..alive.len() {
            let decl = self.graph.decl(id);
            let script = self.files[self.graph.decls[id].0].lang.map(sci_uast::Lang::family) == Some(sci_uast::Lang::TypeScript);
            let offered = self.graph.roots[id].as_deref() == Some(OFFERED);
            let exported = script && self.graph.roots[id].is_none() && decl.reach == read::Reach::Project && decl.public && !decl.default && decl.parent == NONE;
            if alive[id] && !decl.test && exported {
                wanted.insert(id);
            } else if alive[id] && !decl.test && offered {
                offers.push(id);
            }
        }
        if !offers.is_empty() {
            let used = self.graph.used();
            self.offered += offers.into_iter().filter(|id| !used[*id] && !self.outside.used.contains_key(&self.graph.decl(*id).name)).count();
        }
        let named = self.graph.named_from(&wanted);
        let mut order: Vec<Id> = wanted.into_iter().collect();
        order.sort_unstable();
        // The files that offer each name again: one is enough, two when it may be the file itself.
        let mut offering: HashMap<&str, [Option<usize>; 2]> = HashMap::new();
        for (f, facts) in self.files.iter().enumerate() {
            for name in facts.again.keys() {
                let seen = offering.entry(name).or_default();
                if let Some(free) = seen.iter_mut().find(|s| s.is_none()) {
                    *free = Some(f);
                }
            }
        }
        let declares_types = self.declares_types();
        for id in order {
            let (decl, facts) = (self.graph.decl(id), self.graph.file(id));
            let file = |from: &Holder| match from {
                Holder::Decl(d) => self.graph.decls[*d].0,
                Holder::File(f) => *f,
            };
            let own = self.graph.decls[id].0;
            let uses = named.of(id);
            // A test that takes a whole file names what it reads of it.
            let whole = |u: &(Holder, bool, How)| matches!(u.2, How::All | How::Folder) && (u.1 || self.files[file(&u.0)].test);
            let elsewhere = uses.iter().any(|u| file(&u.0) != own && !whole(u)) || self.outside.used.contains_key(&decl.name);
            let again = offering.get(decl.name.as_str()).into_iter().flatten().flatten().any(|f| *f != own);
            if uses.is_empty() || elsewhere || again || !facts.modular || facts.place().is_some() {
                continue;
            }
            let written = declares_types && matches!(decl.kind, "type" | "class");
            self.found.push(Finding {
                path: facts.path.clone(),
                line: decl.line,
                end: decl.line,
                name: decl.path.clone(),
                kind: "export",
                group: "local_export",
                lines: 0,
                total: 0,
                // Its lines are used: only the word can go.
                safe: false,
                why: format!("only the word `export` can go, here and before the names below: its file uses it, and no other of the {} file{} does", self.texts.len(), if self.texts.len() == 1 { "" } else { "s" }),
                check: if written { vec!["the project writes its types to `.d.ts` files, where this one may have to be named".into()] } else { Vec::new() },
                falls_with: Vec::new(),
                used_by: None,
                id: Some(id),
                file: None,
                children: Vec::new(),
                loaders: Vec::new(),
                tested: false,
                spans: vec![(facts.path.clone(), decl.span.0, decl.span.1)],
                risky: written,
                others: 0,
                offers: Vec::new(),
                tests: Vec::new(),
            });
        }
    }

    /// A compiler of TypeScript that writes `.d.ts` files has to name every type that they show.
    fn declares_types(&self) -> bool {
        let says = |text: &str, key: &str| text.split(key).nth(1).is_some_and(|rest| rest.trim_start().strip_prefix(':').is_some_and(|r| r.trim_start().starts_with("true")));
        self.texts.iter().any(|t| text::file_name(&t.path).starts_with("tsconfig") && ["\"declaration\"", "\"composite\""].iter().any(|k| says(&t.text, k)))
    }

    fn parameters(&mut self, alive: &[bool]) {
        let mut wanted = HashSet::new();
        let mut names: HashMap<&str, usize> = HashMap::new();
        for id in 0..alive.len() {
            *names.entry(&self.graph.decl(id).name).or_default() += 1;
        }
        for (id, alive) in alive.iter().enumerate() {
            let decl = self.graph.decl(id);
            let free = self.graph.roots[id].is_none() && !decl.test && !decl.unread.is_empty() && self.graph.file(id).lang.is_some_and(read::known);
            // Methods of one name in several classes agree on their parameters.
            let alone = names[decl.name.as_str()] == 1 || !decl.member && decl.reach != read::Reach::Project;
            let derived = decl.member && self.graph.above(id).is_none_or(|a| !self.graph.decl(a).bases.is_empty());
            if *alive && free && alone && !derived {
                wanted.insert(id);
            }
        }
        let named = self.graph.named_from(&wanted);
        let mut order: Vec<Id> = wanted.into_iter().collect();
        order.sort_unstable();
        for id in order {
            let (decl, facts) = (self.graph.decl(id), self.graph.file(id));
            let uses = named.of(id);
            // Handed over as a value, it must have the form its caller expects.
            let handed = uses.is_empty() || uses.iter().any(|(from, _, how)| matches!(how, How::Text | How::All | How::Folder | How::Path) || !self.called(id, from)) || self.outside.uses(&decl.name);
            if handed {
                continue;
            }
            for (name, line) in &decl.unread {
                self.found.push(Finding {
                    path: facts.path.clone(),
                    line: *line,
                    end: *line,
                    name: format!("{}({name})", decl.path),
                    kind: "parameter",
                    group: "parameter",
                    lines: 0,
                    total: 0,
                    safe: false,
                    why: "the body never reads it, and the function is only called, never handed over".into(),
                    check: vec!["its callers pass it".into()],
                    falls_with: Vec::new(),
                    used_by: None,
                    id: None,
                    file: None,
                    children: Vec::new(),
                    loaders: Vec::new(),
                    tested: false,
                    spans: Vec::new(),
                    risky: false,
                    others: 0,
                    offers: Vec::new(),
                    tests: Vec::new(),
                });
            }
        }
    }

    /// Does this holder only call it?
    fn called(&self, id: Id, from: &Holder) -> bool {
        let (file, holder) = match from {
            Holder::File(f) => (*f, NONE),
            Holder::Decl(d) => self.graph.decls[*d],
        };
        let keys = link::keys(&self.graph.file(id).path);
        let decl = self.graph.decl(id);
        let same = |u: &&read::Use| u.from == holder && if u.how == How::Default { decl.default && keys.contains(&u.word.as_str()) } else { u.word == decl.name };
        self.files[file].uses.iter().filter(same).all(|u| u.called || matches!(u.how, How::Again | How::Idle | How::Module))
    }

    fn settings(&mut self) {
        let mut reads: BTreeMap<(&str, &'static str), Vec<(&str, u32)>> = BTreeMap::new();
        for facts in self.files {
            for (name, line, kind) in &facts.settings {
                reads.entry((name, kind)).or_default().push((&facts.path, *line));
            }
        }
        // A prefix read by pieces holds every name that begins with it as read.
        let prefixes: Vec<&str> = self.files.iter().flat_map(|f| f.prefixes.iter().map(String::as_str)).collect();
        let names: Vec<_> = reads.into_iter().filter(|((name, kind), _)| *kind != "environment" || !prefixes.iter().any(|p| name.starts_with(p))).collect();
        let lonely = sci_engine::parallel(&names, |((name, _), places)| {
            let finder = Finder::new(name);
            self.texts.iter().filter(|t| t.what != What::Mute).all(|t| {
                finder.find(t.text.as_bytes()).is_none() || t.text.lines().enumerate().all(|(n, line)| {
                    !depends::holds(line, name) || places.iter().any(|(p, l)| *p == t.path && *l == n as u32 + 1)
                })
            })
        });
        for ((name, kind), places) in names.into_iter().zip(lonely).filter(|(_, l)| *l).map(|(n, _)| n) {
            let (path, line) = places[0];
            let what = if kind == "environment" { "environment variable" } else { "option" };
            self.found.push(Finding {
                path: path.to_owned(),
                line,
                end: line,
                name: name.to_owned(),
                kind,
                group: "setting",
                lines: 0,
                total: 0,
                safe: false,
                why: format!("this {what} is read here{} and no text, setting or script of the {} file{} sets it or tells about it", more(places.len()), self.texts.len(), if self.texts.len() == 1 { "" } else { "s" }),
                check: vec!["it may be set outside of the project: document it, or remove its reading".into()],
                falls_with: Vec::new(),
                used_by: None,
                id: None,
                file: None,
                children: Vec::new(),
                loaders: Vec::new(),
                tested: false,
                spans: Vec::new(),
                risky: false,
                others: 0,
                offers: Vec::new(),
                tests: Vec::new(),
            });
        }
    }

    fn dependencies(&mut self) {
        // In the folder of the manifest, or above: a workspace has one lock.
        let beside = |manifest: &str, name: &str| {
            let mut folder = text::folder(manifest);
            loop {
                let path = if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
                if let Some(found) = self.texts.iter().find(|t| t.path == path) {
                    return Some(found.text.clone());
                }
                if folder.is_empty() {
                    return None;
                }
                folder = text::folder(folder);
            }
        };
        // A code file is a test by its facts, not only by its name.
        let code_test: HashMap<&str, bool> = self.files.iter().map(|f| (f.path.as_str(), f.test)).collect();
        let is_test = |path: &str| code_test.get(path).copied().unwrap_or_else(|| text::is_test(path));
        let mut needs = Vec::new();
        for t in self.texts {
            let foreign = is_test(&t.path) || t.path.split('/').any(|p| matches!(p, "vendor" | "third_party" | "fixtures" | "templates" | "template"));
            if !foreign && packages::tells(&t.path) {
                needs.extend(depends::needs(&t.path, &t.text, |name| beside(&t.path, name)));
            }
        }
        let modules: HashSet<&str> = self.files.iter().flat_map(|f| f.modules.iter().map(String::as_str)).collect();
        let packages: HashSet<String> = modules.iter().filter_map(|m| m.split('.').next()).map(str::to_ascii_lowercase).collect();
        // Imports that fit no dependency, no module and no crate that is known:
        // a dependency whose name ends by one, or holds it, is taken as used.
        let mut known: HashSet<String> = needs.iter().flat_map(|n| n.keys.iter().cloned()).collect();
        for t in self.texts.iter().filter(|t| text::file_name(&t.path) == "Cargo.toml") {
            let value: toml::Value = t.text.parse().unwrap_or(toml::Value::Boolean(false));
            if let Some(name) = value.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str) {
                known.insert(name.replace('-', "_"));
            }
            if let Some(name) = value.get("lib").and_then(|p| p.get("name")).and_then(toml::Value::as_str) {
                known.insert(name.to_owned());
            }
        }
        for id in 0..self.graph.decls.len() {
            known.insert(self.graph.decl(id).path.split(['.', ':']).next().unwrap_or("").to_owned());
        }
        let mut roots: HashSet<String> = HashSet::new();
        for facts in self.files.iter().filter(|f| matches!(f.lang, Some(sci_uast::Lang::Rust | sci_uast::Lang::Python))) {
            for module in &facts.modules {
                let root = module.split(['.', ':', '/']).next().unwrap_or("");
                if root.len() > 1 && !matches!(root, "std" | "core" | "alloc" | "crate" | "self" | "super" | "test" | "json" | "typing" | "pathlib" | "collections" | "itertools" | "functools" | "datetime" | "logging") {
                    roots.insert(root.to_owned());
                }
            }
        }
        let stray: Vec<String> = roots.into_iter().filter(|r| !known.contains(r)).collect();
        let covered = |need: &depends::Need| {
            matches!(need.kind, depends::Kind::Cargo | depends::Kind::Python)
                && stray.iter().any(|root| {
                    let parts: Vec<&str> = root.split(['-', '_']).filter(|s| s.len() > 2).collect();
                    !parts.is_empty() && need.name.split(['-', '_']).any(|seg| parts.contains(&seg))
                })
        };
        // For a `bin`: the scripts of each package.json, and the
        // strings of each code file, read once for all of them.
        let mut scripts: HashMap<String, Vec<String>> = HashMap::new();
        for t in self.texts.iter().filter(|t| text::file_name(&t.path) == "package.json") {
            let value: serde_json::Value = serde_json::from_str(&t.text).unwrap_or_default();
            if let Some(map) = value["scripts"].as_object() {
                scripts.insert(t.path.clone(), map.values().filter_map(|s| s.as_str().map(str::to_owned)).collect());
            }
        }
        let commands = needs.iter().any(|n| !n.bin.is_empty());
        let strings: Vec<Vec<String>> = self.texts.iter().map(|t| match (t.what, sci_langs::lang_of(&t.path, &t.text)) {
            (What::Mute | What::Tells, _) | (_, None) => Vec::new(),
            _ if !commands => Vec::new(),
            (_, Some(lang)) => depends::strings(&t.text, lang),
        }).collect();
        let used = sci_engine::parallel(&needs, |need| {
            let direct = need.keys.iter().any(|k| {
                let dotted = k.replace(['/', '\\'], ".");
                modules.contains(dotted.as_str()) || modules.contains(k.as_str()) || need.kind == depends::Kind::Python && packages.contains(&k.to_ascii_lowercase())
            });
            if direct {
                return (true, false, false);
            }
            let mut tested = false;
            let keys: Vec<Finder<'_>> = need.keys.iter().map(|k| Finder::new(k)).collect();
            for t in self.texts.iter().filter(|t| t.what != What::Mute && t.what != What::Tells) {
                let manifest = text::file_name(&t.path) == text::file_name(&need.manifest);
                let named = |text: &str| keys.iter().any(|k| depends::named(text, k));
                let found = if manifest && need.kind == depends::Kind::Npm {
                    // Its scripts and its settings count, its own line does not.
                    let mut value: serde_json::Value = serde_json::from_str(&t.text).unwrap_or_default();
                    if let Some(map) = value.as_object_mut() {
                        for table in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies", "overrides", "resolutions", "peerDependenciesMeta", "pnpm", "trustedDependencies", "name", "keywords", "description"] {
                            map.remove(table);
                        }
                    }
                    named(&value.to_string())
                } else if manifest {
                    false
                } else {
                    named(&t.text)
                };
                if found && is_test(&t.path) {
                    tested = true;
                } else if found {
                    return (true, tested, false);
                }
            }
            // A name of its `bin` counts in a script, a shell or CI
            // file, a Makefile, or in a string of the code.
            let mut bin_found = false;
            if !need.bin.is_empty() {
                let bins: Vec<Finder<'_>> = need.bin.iter().map(|k| Finder::new(k)).collect();
                for (i, t) in self.texts.iter().enumerate().filter(|(_, t)| t.what != What::Mute && t.what != What::Tells) {
                    let found = if t.path == need.manifest {
                        scripts.get(t.path.as_str()).is_some_and(|values| values.iter().any(|v| bins.iter().any(|f| depends::named(v, f))))
                    } else if shell_or_ci(&t.path) {
                        bins.iter().any(|f| depends::named(&t.text, f))
                    } else {
                        strings[i].iter().any(|s| need.bin.iter().any(|b| depends::bin_in_string(s, b)))
                    };
                    if found {
                        bin_found = true;
                        if is_test(&t.path) {
                            tested = true;
                        } else {
                            return (true, tested, bin_found);
                        }
                    }
                }
            }
            (false, tested, bin_found)
        });
        // What only builds and checks need is at its place when a test needs it.
        for (need, (_, tested, bin_found)) in needs.iter().zip(used).filter(|(n, u)| !u.0 && !covered(n) && !(u.1 && (n.dev || n.kind == depends::Kind::Go))) {
            self.found.push(Finding {
                path: need.manifest.clone(),
                line: need.line,
                end: need.line,
                name: need.name.clone(),
                kind: "dependency",
                group: if tested { "test_only" } else { "dependency" },
                lines: 1,
                total: 0,
                safe: false,
                why: if tested { "only tests import it or name it".into() } else { format!("no code, script or setting among {} file{} imports it or names it", self.texts.len(), if self.texts.len() == 1 { "" } else { "s" }) },
                check: vec![if need.bin_unknown && !bin_found { "it has a command of its own, whose name is not known here".into() } else { "remove it, then install, build and run the tests".into() }],
                falls_with: Vec::new(),
                used_by: None,
                id: None,
                file: None,
                children: Vec::new(),
                loaders: Vec::new(),
                tested: false,
                spans: Vec::new(),
                risky: false,
                others: 0,
                offers: Vec::new(),
                tests: Vec::new(),
            });
        }
    }
}

/// A shell file, a CI file or a Makefile, where a command stands as itself.
fn shell_or_ci(path: &str) -> bool {
    let name = text::file_name(path);
    name == "Makefile" || name == "makefile" || name == "GNUmakefile" || path.ends_with(".mk")
        || [".sh", ".bash", ".zsh", ".fish", ".ksh"].iter().any(|e| path.ends_with(e))
        || matches!(name, "Jenkinsfile" | ".gitlab-ci.yml" | ".gitlab-ci.yaml" | "azure-pipelines.yml" | ".travis.yml")
        || path.starts_with(".github/workflows/") || path.contains("/.github/workflows/") || path.contains("/.circleci/")
}

/// The imports of a Python file: module as written, names it brings, line.
fn python_imports(path: &str, written: &str) -> Vec<(String, Vec<String>, u32)> {
    let Some(tree) = sci_langs::read(path, written) else { return Vec::new() };
    let mut starts = vec![0u32];
    starts.extend(written.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1));
    (0..tree.nodes.len() as sci_uast::NodeId).filter_map(|id| {
        let node = tree.node(id);
        (node.kind == sci_uast::Kind::Import).then(|| {
            let brought: Vec<String> = tree.children(id).filter(|c| tree.node(*c).kind == sci_uast::Kind::ImportName).map(|c| tree.name(c).to_owned()).collect();
            (tree.name(id).to_owned(), brought, starts.partition_point(|s| *s <= node.start) as u32)
        })
    }).collect()
}

/// The line of the import in `holder` that really leads to `target`,
/// by the resolution of Python imports: packages, `src/` folders and
/// relative imports. Only when no import leads to a file of the
/// project does the bare name still count, against a file that is
/// alone with that name.
fn python_leads(holder: &str, imports: &[(String, Vec<String>, u32)], target: &str, names: &HashSet<String>, stems: &HashMap<String, usize>) -> Option<u32> {
    let candidates = |module: &str, brought: &[String]| -> Vec<String> {
        let mut out = vec![module.to_owned()];
        for name in brought.iter().filter(|n| !n.is_empty() && n.as_str() != "*") {
            out.push(format!("{module}.{name}"));
        }
        out
    };
    let mut led_somewhere = false;
    for (module, brought, line) in imports {
        for cand in candidates(module, brought).iter().filter(|c| !c.trim_matches('.').is_empty()) {
            let Some(found) = lost::python_file(holder, cand, names).filter(|t| lost::rooted(holder, cand, t)) else { continue };
            if found == target {
                return Some(*line);
            }
            led_somewhere = true;
        }
    }
    if led_somewhere {
        return None;
    }
    let stem = text::stem(target);
    (stems.get(stem).copied() == Some(1)).then(|| imports.iter().find_map(|(module, brought, line)| candidates(module, brought).iter().any(|c| c.rsplit('.').next() == Some(stem)).then_some(*line))).flatten()
}

fn more(count: usize) -> String {
    if count > 1 { format!(" and {} more", count - 1) } else { String::new() }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_jvm;
#[cfg(test)]
mod tests_answers;
