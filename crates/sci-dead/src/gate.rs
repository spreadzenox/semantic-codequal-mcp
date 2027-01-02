//! The last look before an answer is given: the word itself, in the text.
//!
//! What the trees and the links say may be wrong. An answer is kept only when
//! its name stands nowhere in the project outside of its own declaration,
//! comments and texts for people; everything else is held back with the reason.
use crate::link::{Graph, Id};
use crate::read::{Reach, NONE};
use crate::text::{self, What};
use crate::{frames, jvm, kept, read, walks, Finding, Text};
use sci_uast::Lang;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The groups shown when nothing more is asked for.
pub const SHOWN: [&str; 2] = ["unused", "local_export"];

/// Before the dead code that names what tests alone reach.
pub const DEAD_TOO: &str = "dead code names it too: ";
/// Why the longest of functions that call each other is told.
pub const RING: &str = "only itself and what falls with it name it";

/// Why a public name of a published package is not told as unused.
const GIVEN: &str = "only code outside could ask for it: package.json has no `exports`, so who installs the package can open this file";
/// The same where nothing says that the package is published, nor that it is not: told, and never as safe.
pub const MAYBE: &str = "if this package is published, code outside could open it; \"private\": true in package.json says it is not";
/// Why a part of a kit of components is not told.
const KIT: &str = "components.json says that a generator copied it in: such a kit is updated as a whole";
/// Its name stands elsewhere, but only as another declaration of its name.
const ELSEWHERE: &str = "its name is written elsewhere too: it may be this one";
/// An out-of-line definition whose declaration is nowhere here: not cut.
pub const UNDECLARED: &str = "its declaration was not found";

/// Lines under which an answer, true or not, is hardly worth a change: a
/// constant, an accessor.
const WORTH: u32 = 5;

/// `(text, from, to)`
type Span = (usize, u32, u32);

/// Where the word of a declaration stands: naming it, or naming another of its name.
#[derive(Clone, Copy)]
enum Mention {
    /// A place that names this declaration.
    Place((usize, usize)),
    /// Places there are, but each is a declaration of its name, or bound to one in its file.
    Elsewhere,
}

/// What is taken as removed, by text; the last ones can be put back.
#[derive(Default)]
struct Gone {
    spans: HashMap<usize, Vec<(u32, u32)>>,
    order: Vec<usize>,
}

impl Gone {
    fn of(spans: impl IntoIterator<Item = Span>) -> Self {
        let mut out = Self::default();
        out.extend(spans);
        out
    }

    fn extend(&mut self, spans: impl IntoIterator<Item = Span>) {
        for (text, from, to) in spans {
            self.spans.entry(text).or_default().push((from, to));
            self.order.push(text);
        }
    }

    /// Only the first `count` stay.
    fn back_to(&mut self, count: usize) {
        for text in self.order.drain(count..) {
            self.spans.get_mut(&text).map(Vec::pop);
        }
    }

    fn holds(&self, text: usize, at: usize) -> bool {
        self.spans.get(&text).is_some_and(|spans| spans.iter().any(|(from, to)| (*from..*to).contains(&(at as u32))))
    }
}

/// Dead code that other dead code names, by declaration and by the file that loads it.
#[derive(Default)]
struct Below {
    of_decl: HashMap<Id, usize>,
    of_file: HashMap<usize, Vec<usize>>,
}

/// `(text, place in it)` of each wanted word, comments left out.
type Mentions<'a> = HashMap<&'a str, Vec<(usize, usize)>>;

/// What is asked of a text for each of its declarations, found once.
struct Page<'a> {
    lines: Vec<&'a str>,
    /// Where the first space without a name opens.
    unnamed: usize,
    /// A source that it includes and that is not here.
    brought: Option<&'a str>,
}

pub struct Gate<'a> {
    /// Folders of Rust packages in which the build writes code that is then included.
    built: Vec<String>,
    /// Qt goes through the slots of an object, by their names.
    slots: bool,
    walks: walks::Walks,
    graph: &'a Graph<'a>,
    texts: &'a [Text],
    /// The text of each file of the graph.
    text_of: HashMap<usize, usize>,
    file_of: HashMap<usize, usize>,
    mentions: Mentions<'a>,
    /// Where a wanted name stands alone as a whole text, by that name.
    strings: HashMap<String, Vec<(usize, usize)>>,
    /// The names of all the files, and the folders where one is loaded by another.
    names: HashSet<&'a str>,
    busy: HashMap<&'a str, usize>,
    /// Where dead declarations of a name write it: thousands of files of C may
    /// each have their own `struct Vec`.
    declared: Mutex<HashMap<(&'a str, bool), Arc<HashSet<(usize, usize)>>>>,
    /// The dead declarations that have one name in one text, where there are several.
    forms: HashMap<(usize, &'a str), Vec<Span>>,
    /// Where the lines of a text end.
    lines: Mutex<HashMap<usize, Vec<usize>>>,
    pages: Mutex<HashMap<usize, Arc<Page<'a>>>>,
    /// What tells against each, whatever is removed.
    doubts: Mutex<HashMap<Id, Option<String>>>,
    comments: Mutex<HashMap<usize, Arc<Vec<(usize, usize)>>>>,
    /// The lists of each text that offer names again.
    lists: HashMap<usize, Vec<(usize, usize)>>,
    /// The parts of each text that are tests.
    tests: HashMap<usize, Vec<(u32, u32)>>,
    alive: &'a [bool],
    /// Declarations a use stands for by a type that holds them, a class under theirs or one theirs is under.
    surely: HashSet<Id>,
    loaded: &'a [bool],
    /// Files of Java and Kotlin copied from another project.
    copied: Vec<bool>,
    /// Something of Java or Kotlin starts by itself here: else, it is there for others.
    runs: bool,
    /// It changes a game, whose code, loader and other mods are not here.
    modded: bool,
    /// Files of C whose functions are for the most part called by nobody
    /// here, with how many and of how many: a layer under something else.
    layers: HashMap<usize, (usize, usize)>,
    /// The gems that the project asks for, in small letters and in one word.
    gems: HashSet<String>,
    /// The modules of Ruby written here.
    modules: HashSet<String>,
    php: crate::php::Php,
    /// Where a generator of components puts its own: they are updated as a whole.
    kits: Vec<(String, String)>,
    /// What stands in for published packages.
    stand_ins: Vec<String>,
    /// `OPT(ao, rate)`, for a program that calls `ao_set_rate`.
    pasted: HashSet<String>,
    /// Fixed text a `#define` pastes names with, with its place: a name that
    /// begins or ends with it may be made by that macro.
    pastes: Vec<(bool, String, String, u32)>,
}

/// The names that macros of C make out of several pieces:
/// `#define OPT(p, n) p ## _set_ ## n`, then `OPT(ao, rate)`.
fn pasted(texts: &[Text]) -> HashSet<String> {
    let family = |t: &&Text| matches!(sci_langs::lang_of(&t.path, &t.text), Some(Lang::C | Lang::Cpp)) || t.path.ends_with(".h") || t.path.ends_with(".def");
    let listed = |inside: &str| inside.split(',').map(|p| p.trim().to_owned()).collect::<Vec<_>>();
    // For a macro, its parameters, each name in pieces and its body.
    let mut macros: HashMap<&str, Vec<(Vec<String>, Vec<Vec<&str>>, &str)>> = HashMap::new();
    for t in texts.iter().filter(family).filter(|t| t.text.contains("##")) {
        for (at, m) in t.text.match_indices("define ") {
            let rest = &t.text[at + m.len()..];
            let mut end = 0;
            for line in rest.split_inclusive('\n') {
                end += line.len();
                if !line.trim_end().ends_with('\\') {
                    break;
                }
            }
            let Some((name, tail)) = rest[..end].split_once('(').filter(|(n, _)| n.chars().all(text::is_word)) else { continue };
            let Some((params, body)) = tail.split_once(')') else { continue };
            let mut chains: Vec<Vec<&str>> = Vec::new();
            let mut last = usize::MAX;
            for (i, _) in body.match_indices("##") {
                let before = body[..i].trim_end();
                let before = &before[before.rfind(|c| !text::is_word(c)).map_or(0, |n| n + 1)..];
                let after = body[i + 2..].trim_start();
                let after = &after[..after.find(|c| !text::is_word(c)).unwrap_or(after.len())];
                let start = body.len() - body[i + 2..].trim_start().len();
                match chains.last_mut().filter(|_| body[..i].trim_end().len() == last) {
                    Some(chain) => chain.push(after),
                    None => chains.push(vec![before, after]),
                }
                last = start + after.len();
            }
            macros.entry(name).or_default().push((listed(params), chains, body));
        }
    }
    let mut out = HashSet::new();
    if macros.is_empty() {
        return out;
    }
    // `CAT(a, b)` pastes through `CAT_(a, b)`: a call in a body to a macro
    // that pastes gives this macro its pieces, with its arguments for theirs.
    fn given_refs(inside: &str) -> Vec<&str> {
        inside.split(',').map(str::trim).collect()
    }
    for _ in 0..=macros.len() {
        let snapshot: Vec<(&str, usize, Vec<String>, Vec<Vec<&str>>, &str)> = macros
            .iter()
            .flat_map(|(name, forms)| forms.iter().enumerate().map(move |(at, (params, chains, body))| (*name, at, params.clone(), chains.clone(), *body)))
            .collect();
        let mut changed = false;
        for (name, form, _, _, body) in &snapshot {
            for (at, word) in text::words(body) {
                if word == *name || !macros.contains_key(word) {
                    continue;
                }
                let Some(given) = body[at + word.len()..].trim_start().strip_prefix('(').and_then(|r| r.split(')').next()).filter(|g| g.len() < 400) else { continue };
                let given = given_refs(given);
                for (_, _, iparams, ichains, _) in snapshot.iter().filter(|&(iname, _, _, _, _)| *iname == word) {
                    if !iparams.is_empty() && given.len() != iparams.len() {
                        continue;
                    }
                    for chain in ichains {
                        let pieces: Vec<&str> = chain
                            .iter()
                            .map(|piece| {
                                iparams
                                    .iter()
                                    .position(|p| p == piece)
                                    .and_then(|i| given.get(i).copied())
                                    .filter(|a| text::words(a).count() == 1)
                                    .unwrap_or(*piece)
                            })
                            .collect();
                        let chains = &mut macros.get_mut(*name).expect("a macro of the snapshot")[*form].1;
                        if !chains.contains(&pieces) {
                            chains.push(pieces);
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    for t in texts.iter().filter(family) {
        for (at, word) in text::words(&t.text) {
            let Some(forms) = macros.get(word) else { continue };
            let Some(given) = t.text[at + word.len()..].trim_start().strip_prefix('(').and_then(|r| r.split(')').next()).filter(|g| g.len() < 400) else { continue };
            let given = listed(given);
            for (params, chains, _) in forms {
                for chain in chains {
                    out.insert(chain.iter().map(|piece| params.iter().position(|p| p == piece).and_then(|i| given.get(i)).map_or(*piece, String::as_str)).collect());
                }
            }
        }
    }
    out
}

/// `module Shop::Priced`: `Priced`.
fn modules(texts: &[Text]) -> HashSet<String> {
    let ruby = texts.iter().filter(|t| t.path.ends_with(".rb"));
    ruby.flat_map(|t| t.text.lines()).filter_map(|l| l.trim_start().strip_prefix("module ")).filter_map(|n| text::words(n.split(['#', ';']).next()?).last().map(|w| w.1.to_owned())).collect()
}

/// What stands around a method of Ruby, from the nearest: the lines that open
/// each block, less and less far to the right.
fn around<'t>(lines: &[&'t str]) -> Vec<&'t str> {
    let depth = |l: &str| l.len() - l.trim_start().len();
    let mut out = Vec::new();
    let Some(mut edge) = lines.last().map(|l| depth(l)) else { return out };
    for line in lines.iter().rev().skip(1).filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')) {
        if depth(line) < edge {
            edge = depth(line);
            out.push(line.trim());
        }
    }
    out
}

/// The lines of a class of Ruby that run when it is read, its methods left out.
fn loose<'t>(body: &'t str) -> Vec<&'t str> {
    let depth = |l: &str| l.len() - l.trim_start().len();
    let mut inside: Option<usize> = None;
    let mut out = Vec::new();
    for line in body.lines().skip(1).filter(|l| !l.trim().is_empty()) {
        match inside {
            Some(edge) if depth(line) > edge => {}
            Some(_) if line.trim_start().starts_with("end") => inside = None,
            _ if line.trim_start().starts_with("def ") && !line.trim_end().ends_with(" end") && !line.contains(") =") => inside = Some(depth(line)),
            _ => {
                inside = None;
                out.push(line.trim());
            }
        }
    }
    out
}


/// `gem "fast-image"`, `add_dependency "fast_image"`, a line of a lock.
fn gems(texts: &[Text]) -> HashSet<String> {
    let bare = |name: &str| name.replace(['-', '_'], "").to_lowercase();
    let mut out = HashSet::new();
    for t in texts {
        let file = called(&t.path);
        let locked = file == "Gemfile.lock";
        if !locked && file != "Gemfile" && !file.ends_with(".gemspec") {
            continue;
        }
        for line in t.text.lines() {
            let name = if locked {
                line.strip_prefix("    ").filter(|l| !l.starts_with(' ')).and_then(|l| l.split(' ').next())
            } else {
                line.split_once("gem ").or(line.split_once("dependency")).and_then(|(_, r)| r.split(['"', '\'']).nth(1))
            };
            out.extend(name.map(bare));
        }
    }
    // Those that are written here.
    for t in texts {
        if let Some(own) = called(&t.path).strip_suffix(".gemspec") {
            out.remove(&bare(own));
        }
    }
    out
}

fn plain(name: &str) -> &str {
    name.trim_start_matches('$').trim_end_matches(['!', '?', '='])
}

/// A word that is a whole text: `"Error"`.
fn whole_quoted(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let Some(&quote) = at.checked_sub(1).and_then(|i| bytes.get(i)) else { return false };
    if !matches!(quote, b'"' | b'\'' | b'`') {
        return false;
    }
    let end = at + text[at..].find(|c: char| !text::is_word(c)).unwrap_or(text.len() - at);
    bytes.get(end) == Some(&quote)
}

/// `//go:build ruleguard`: a tag that no usual build gives.
fn left_out(source: &str) -> Option<&str> {
    let tag = source.lines().take(40).take_while(|l| !l.starts_with("package ")).find_map(|l| l.strip_prefix("//go:build "))?.trim();
    let usual = ["linux", "darwin", "windows", "unix", "cgo", "amd64", "arm64", "arm", "386", "wasm", "js", "freebsd", "openbsd", "netbsd", "android", "ios", "race", "riscv64"];
    (tag.chars().all(|c| c.is_alphanumeric() || c == '_') && !usual.contains(&tag) && !tag.starts_with("go1")).then_some(tag)
}

/// `'order.created'`, for a program that calls `order_created`.
fn spelled(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut from = None;
    for (at, b) in text.bytes().enumerate() {
        match (b, from) {
            (b'\'' | b'"', Some(start)) if at > start => {
                let word = &text[start..at];
                if word.contains(['.', ':']) && word.starts_with(|c: char| c.is_ascii_lowercase()) && word.ends_with(|c: char| c.is_ascii_lowercase()) {
                    out.push((start, word.replace(['.', ':', '-'], "_")));
                }
                from = Some(at + 1);
            }
            (b'\'' | b'"', _) => from = Some(at + 1),
            (b'a'..=b'z' | b'0'..=b'9' | b'.' | b':' | b'-' | b'_', Some(_)) => {}
            _ => from = None,
        }
    }
    out
}

/// `ex` of `src/main/java/ex/Worker.java`.
fn package(path: &str) -> Option<String> {
    for root in ["src/main/java/", "src/test/java/", "src/main/kotlin/", "src/test/kotlin/", "src/androidTest/java/", "src/androidTest/kotlin/"] {
        if let Some(at) = path.find(root) {
            let folder = text::folder(&path[at + root.len()..]);
            if !folder.is_empty() {
                return Some(folder.replace('/', "."));
            }
        }
    }
    None
}

/// How a name may be written whole in a text: `greet`, `Worker.greet`, `ex.Worker.greet`, with `::` too.
fn string_names(graph: &Graph, id: Id) -> Vec<String> {
    let decl = graph.decl(id);
    let mut out = vec![plain(&decl.name).to_owned(), decl.name.clone(), decl.path.clone()];
    if let Some(pkg) = package(&graph.file(id).path) {
        out.push(format!("{pkg}.{}", decl.path));
    }
    let scoped: Vec<String> = out.iter().filter(|n| n.contains('.')).map(|n| n.replace('.', "::")).collect();
    out.extend(scoped);
    out.sort();
    out.dedup();
    out.into_iter().filter(|n| !n.is_empty()).collect()
}

/// Whether a whole text stands where it can name code at run time: an argument
/// of a call (`getattr(x, "run")`), or the value in a table or a setting
/// (`handler: "greet"`). A key (`"build": …`), a path (`from './tools'`), a
/// name in a list of exports, a label of a test, a title and a log line only
/// write the word. The same few checks serve every language, from the text
/// around the quotes alone.
fn by_name(text: &str, at: usize, past: usize) -> bool {
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80;
    let last = |to: usize| {
        let mut s = to;
        while s > 0 && (b[s - 1].is_ascii_alphanumeric() || matches!(b[s - 1], b'_' | b'$') || b[s - 1] >= 0x80) {
            s -= 1;
        }
        text[text.floor_char_boundary(s)..to].to_ascii_lowercase()
    };
    let said = [
        "describe", "it", "test", "context", "specify", "feature", "scenario", "example", "suite", "xdescribe", "xit", "fit", "todo", "testcase", "subtest", "displayname", "display_name",
        "log", "info", "warn", "warning", "error", "debug", "trace", "print", "println", "eprintln", "printf", "fprintf", "sprintf", "echo", "puts", "write", "writeln", "alert", "dump",
        "title", "heading", "headline", "caption", "settitle", "set_title", "translate", "gettext", "_",
        "require", "require_relative", "import", "import_module", "__import__", "include", "include_str", "include_bytes", "from",
    ];
    if text[at..past].contains('/') {
        return false;
    }
    // A key, a name being defined, or a text of its own: `"build": …`, `"greet" => …`, `"greet".len()`.
    let mut a = past;
    while a < b.len() && b[a].is_ascii_whitespace() {
        a += 1;
    }
    if a < b.len() && matches!(b[a], b':' | b'.' | b'(' | b'=') {
        return false;
    }
    let mut e = at;
    while e > 0 && b[e - 1].is_ascii_whitespace() {
        e -= 1;
    }
    if e == 0 {
        return true;
    }
    // The word just before it, with no bracket between: `from './x'`, `describe "x"`, `puts "x"`.
    if said.contains(&last(e).as_str()) {
        return false;
    }
    // A title is not a handler: `title: "greet"`, `title = "greet"`.
    let sep = if e >= 2 && b[e - 2] == b'=' && b[e - 1] == b'>' { e - 2 } else if matches!(b[e - 1], b':' | b'=') { e - 1 } else { e };
    if sep < e {
        let mut t = sep;
        while t > 0 && b[t - 1].is_ascii_whitespace() {
            t -= 1;
        }
        if ["title", "heading", "headline", "caption", "label", "__all__"].contains(&last(t).as_str()) {
            return false;
        }
    }
    // A list of what a package offers: `__all__ = ["greet"]`, `"exports": ["greet"]`.
    let line = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    if text::words(line).any(|(_, w)| w == "__all__") {
        return false;
    }
    if text::words(line).any(|(_, w)| w == "exports") && line.find('[').is_some_and(|open| !line[open..].contains(']')) {
        return false;
    }
    // The call it is an argument of, when there is one: not a label, a log line or a load.
    let (mut k, mut depth, mut open) = (at, 0i32, None);
    while k > 0 {
        k -= 1;
        match b[k] {
            b')' | b']' | b'}' => depth += 1,
            b'(' => {
                if depth == 0 {
                    open = Some(k);
                    break;
                }
                depth -= 1;
            }
            b'[' | b'{' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            b';' if depth == 0 => break,
            _ => {}
        }
    }
    if let Some(k) = open {
        let mut e = k;
        while e > 0 && (b[e - 1].is_ascii_whitespace() || matches!(b[e - 1], b'!' | b'?')) {
            e -= 1;
        }
        let mut s = e;
        while s > 0 && (word(b[s - 1]) || matches!(b[s - 1], b'.' | b':')) {
            s -= 1;
        }
        let chain = text[text.floor_char_boundary(s)..e].to_ascii_lowercase();
        // `t.Run("greet", …)` in Go: a label of a subtest, not a call by name.
        if chain == "t.run" || chain.ends_with(".t.run") {
            return false;
        }
        for part in chain.split(['.', ':']) {
            if !part.is_empty() && (said.contains(&part) || part.starts_with("assert")) {
                return false;
            }
        }
    }
    true
}

/// Texts written whole, of the names wanted: `"greet"`, `'greet'`, `"ex.Worker"`.
/// Comments hold no texts; a character of C or Rust is no text either.
fn quoted(text: &str, lang: Option<Lang>, comments: &[(usize, usize)], wanted: &HashSet<String>) -> Vec<(usize, String)> {
    let single = lang.is_none_or(|l| matches!(l, Lang::Python | Lang::Ruby | Lang::Php | Lang::JavaScript | Lang::TypeScript));
    let back = lang.is_some_and(|l| matches!(l, Lang::JavaScript | Lang::TypeScript | Lang::Go));
    let lines = lang.is_some_and(|l| matches!(l, Lang::Python | Lang::Ruby | Lang::Php));
    let b = text.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut c) = (0, 0);
    while i < b.len() {
        while c < comments.len() && comments[c].1 <= i {
            c += 1;
        }
        if c < comments.len() && comments[c].0 <= i {
            i = comments[c].1;
            continue;
        }
        let q = b[i];
        if !(q == b'"' || q == b'`' && back || q == b'\'' && single) {
            i += 1;
            continue;
        }
        if q != b'`' && b[i..].starts_with(&[q, q, q]) {
            let mark = &text[i..i + 3];
            if let Some(end) = text[i + 3..].find(mark) {
                let content = &text[i + 3..i + 3 + end];
                if wanted.contains(content) && by_name(text, i, i + 3 + end + 3) {
                    out.push((i, content.to_owned()));
                }
                i += 3 + end + 3;
                continue;
            }
            i += 1;
            continue;
        }
        let (mut j, mut closed) = (i + 1, false);
        while j < b.len() {
            match b[j] {
                b'\\' if q != b'`' => j += 2,
                x if x == q => {
                    closed = true;
                    break;
                }
                b'\n' if q != b'`' && !lines => break,
                _ => j += 1,
            }
        }
        if closed {
            let content = &text[i + 1..j];
            if wanted.contains(content) && by_name(text, i, j + 1) {
                out.push((i, content.to_owned()));
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// Packages of Rust that include what their build wrote, by folder.
fn built(texts: &[Text]) -> Vec<String> {
    let packages: Vec<&str> = texts.iter().filter_map(|t| t.path.strip_suffix("Cargo.toml")).collect();
    let mut out: Vec<String> = texts.iter().filter(|t| t.path.ends_with(".rs"))
        .filter(|t| t.text.match_indices("include!(").any(|(at, _)| !t.text[..at].ends_with(text::is_word) && t.text[at..].lines().take(3).any(|l| l.contains("OUT_DIR"))))
        .filter_map(|t| packages.iter().filter(|p| t.path.starts_with(**p)).max_by_key(|p| p.len()))
        .map(|p| (*p).to_owned()).collect();
    out.sort();
    out.dedup();
    out
}

/// Is the place at the end of this text under `public slots:`?
fn in_slots(before: &str) -> bool {
    before.lines().rev().map(str::trim).find(|l| l.ends_with(':') && ["public", "private", "protected", "signals", "Q_SIGNALS", "slots", "Q_SLOTS"].iter().any(|w| l.starts_with(w)) || l.starts_with("class ")).is_some_and(|l| l.to_lowercase().contains("slots"))
}

/// `This function is never called, but holds texts to translate`, `@deprecated`.
fn kept_on_purpose(above: &[&str], said: &str) -> Option<&'static str> {
    let marks = ["never called", "not called", "never used", "gettext", "deprecated", "backward compat", "backwards compat", "for compatibility", "kept for", "reserved for", "// reserved", "by plugins", "for plugins", "by extensions"];
    let above = above.iter().rev().take(12).map(|l| l.to_lowercase()).collect::<Vec<_>>();
    // `"""Find deprecated rows."""` tells what it does, `"""Deprecated: use b."""` what it is.
    let old = |l: &str| { let l = l.trim_start_matches(|c: char| !c.is_alphabetic()).to_lowercase(); l.starts_with("deprecated") || l.contains("is deprecated") };
    marks.into_iter().find(|m| above.iter().any(|l| l.contains(m))).or_else(|| said.lines().any(old).then_some("deprecated"))
}

/// The text that begins the body of a function of Python and tells what it is.
fn docstring(lang: Lang, own: &str) -> &str {
    if lang != Lang::Python {
        return "";
    }
    let mut at = 0;
    for line in own.split_inclusive('\n').take(20) {
        at += line.len();
        if line.split('#').next().is_some_and(|l| l.trim_end().ends_with(':')) {
            let said = own[at..].trim_start().trim_start_matches(['r', 'R']);
            return ["\"\"\"", "'''"].iter().find_map(|q| said.strip_prefix(q)?.split(q).next()).unwrap_or("");
        }
    }
    ""
}

/// What stands on the line of a declaration for it: a mark before its name, a comment, `__attribute__((unused))`.
fn beside(comments: &[(usize, usize)], text: &str, start: usize, line: &str, name: &str) -> String {
    let mut out: String = comments.iter().filter(|c| c.0 < start + line.len() && c.1 > start).flat_map(|c| [&text[c.0.max(start)..c.1.min(start + line.len())], " "]).collect();
    let at = text::words(line).find(|w| plain(w.1) == name).map_or(0, |w| w.0);
    // Its type may be `UnusedRow`: only the word itself is a mark.
    let marks = |w: &str| matches!(w, "dead_code" | "unused" | "maybe_unused") || w.contains("UNUSED") && !w.contains(char::is_lowercase);
    let (before, after) = line.split_at(at);
    let given = after.find("__attribute__").map_or("", |a| &after[a..]);
    for (_, word) in text::words(before).chain(text::words(given)).filter(|w| marks(w.1)) {
        out += word;
        out.push(' ');
    }
    if before.contains("@Deprecated") || before.contains("[Obsolete") {
        out += "deprecated";
    }
    out
}

fn calls_its_base(lang: Lang, name: &str, body: &str) -> bool {
    let calls = |before: &str| body.match_indices(before).any(|(at, _)| body[at + before.len()..].strip_prefix(name).is_some_and(|r| r.trim_start().starts_with(['(', '<'])));
    match lang {
        Lang::Ruby => text::words(body).any(|(at, w)| w == "super" && !body[..at].ends_with([':', '.', '"'])),
        Lang::Python => calls("super().") || body.contains("super(") && calls(")."),
        Lang::Php => calls("parent::"),
        Lang::CSharp => calls("base."),
        // Its own first line names its class.
        Lang::Cpp => body.split_once('{').is_some_and(|(_, inside)| inside.match_indices("::").any(|(at, m)| inside[at + m.len()..].strip_prefix(name).is_some_and(|r| r.trim_start().starts_with('(')))),
        Lang::JavaScript | Lang::TypeScript | Lang::Java | Lang::Kotlin | Lang::Swift => calls("super."),
        _ => false,
    }
}

fn known<T>(kept: &Mutex<T>) -> MutexGuard<'_, T> {
    kept.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'a> Gate<'a> {
    pub fn new(graph: &'a Graph<'a>, texts: &'a [Text], found: &[Finding], others: &'a HashMap<Id, Vec<String>>, alive: &'a [bool], surely: HashSet<Id>, loaded: &'a [bool]) -> Self {
        let by_path: HashMap<&str, usize> = texts.iter().enumerate().map(|(i, t)| (t.path.as_str(), i)).collect();
        let text_of: HashMap<usize, usize> = graph.files.iter().enumerate().filter_map(|(f, facts)| Some((f, *by_path.get(facts.path.as_str())?))).collect();
        let mut wanted: HashSet<&'a str> = HashSet::new();
        let classes: HashSet<Id> = found.iter().filter(|f| f.id.is_some_and(|id| graph.decl(id).kind == "class")).filter_map(|f| f.id).collect();
        wanted.extend((0..alive.len()).filter(|id| graph.above(*id).is_some_and(|a| classes.contains(&a))).flat_map(|id| [Some(plain(&graph.decl(id).name)), frames::handler_word(plain(&graph.decl(id).name))].into_iter().flatten()));
        for finding in found {
            wanted.extend(finding.id.iter().chain(&finding.children).map(|id| plain(&graph.decl(*id).name)));
            wanted.extend(finding.id.iter().chain(&finding.children).filter_map(|id| frames::handler_word(plain(&graph.decl(*id).name))));
            wanted.extend(finding.id.map(|id| text::stem(&graph.file(id).path)));
            wanted.extend(finding.id.and_then(|id| underlined(graph.decl(id))));
            wanted.extend(finding.id.iter().flat_map(|id| others.get(id)).flatten().map(String::as_str));
            if let Some(f) = finding.file {
                wanted.insert(called(&graph.files[f].path));
                wanted.extend(graph.held(f).map(|id| plain(&graph.decl(id).name)));
            }
        }
        let mut wanted_strings: HashSet<String> = HashSet::new();
        for finding in found {
            wanted_strings.extend(finding.id.iter().chain(&finding.children).flat_map(|id| string_names(graph, *id)));
        }
        let found = sci_engine::parallel(texts, |t| {
            // A page that explains how to call it is a promise; a list of changes is not.
            let history = t.what == What::Tells && t.path.to_ascii_lowercase().contains("change") || t.what == What::Tells && t.path.to_ascii_lowercase().contains("release");
            if t.what == What::Mute || history {
                return Vec::new();
            }
            let coded = |at: usize, w: &str| t.what != What::Tells || text::compound(w) || t.text[..at].ends_with(['`', '.', ':', '>']);
            let mut out: Vec<(String, usize)> = text::words(&t.text).map(|(at, w)| (at, plain(w))).filter(|(at, w)| wanted.contains(w) && coded(*at, w)).map(|(at, w)| (w.to_owned(), at)).collect();
            if t.what != What::Tells {
                out.extend(spelled(&t.text).into_iter().filter(|(_, w)| wanted.contains(w.as_str())).map(|(at, w)| (w, at)));
                out.sort_by_key(|o| o.1);
            }
            if let Some(lang) = sci_langs::lang_of(&t.path, &t.text).filter(|l| !out.is_empty() && !(l.family() == Lang::Java && jvm::versions(&t.text))) {
                // Of a page, those of its scripts: `//` is an address in the rest.
                let comments = read::comments(lang, &sci_langs::code(&t.path, &t.text));
                out.retain(|(_, at)| {
                    let next = comments.partition_point(|c| c.1 <= *at);
                    comments.get(next).is_none_or(|c| *at < c.0)
                });
            }
            out
        });
        let mut mentions: Mentions<'a> = HashMap::new();
        for (t, words) in found.into_iter().enumerate() {
            for (word, at) in words {
                if let Some(word) = wanted.get(word.as_str()) {
                    mentions.entry(word).or_default().push((t, at));
                }
            }
        }
        let mut tests: HashMap<usize, Vec<(u32, u32)>> = texts.iter().enumerate().filter(|(_, t)| text::is_test(&t.path)).map(|(i, _)| (i, vec![(0, u32::MAX)])).collect();
        for (f, facts) in graph.files.iter().enumerate() {
            let Some(t) = text_of.get(&f) else { continue };
            // A Rust file its declaration made production is no test, whatever its name.
            if facts.lang == Some(Lang::Rust) && !facts.test {
                tests.remove(t);
            }
            if facts.test {
                tests.entry(*t).or_default().push((0, u32::MAX));
            } else {
                let spans: Vec<_> = facts.decls.iter().filter(|d| d.test).map(|d| d.span).chain(facts.previews.iter().copied()).collect();
                if !spans.is_empty() {
                    tests.entry(*t).or_default().extend(spans);
                }
            }
        }
        let written = sci_engine::parallel(texts, |t| {
            if !matches!(t.what, What::Code | What::Uses) {
                return Vec::new();
            }
            let lang = sci_langs::lang_of(&t.path, &t.text);
            let comments = lang.map_or_else(Vec::new, |lang| read::comments(lang, &sci_langs::code(&t.path, &t.text)));
            quoted(&t.text, lang, &comments, &wanted_strings)
        });
        let mut strings: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (t, spots) in written.into_iter().enumerate() {
            for (at, word) in spots {
                strings.entry(word).or_default().push((t, at));
            }
        }
        let lists = texts.iter().enumerate().filter(|(_, t)| t.what == What::Code).map(|(i, t)| (i, crate::offers::lists(&t.path, &t.text))).filter(|l| !l.1.is_empty()).collect();
        let file_of = text_of.iter().map(|(f, t)| (*t, *f)).collect();
        let layers = (0..graph.files.len()).filter_map(|f| Some((f, layer(graph, f, alive)?))).collect();
        let built = built(texts);
        let slots = texts.iter().any(|t| t.text.contains("metaObject()") && (t.text.contains("methodCount()") || t.text.contains("->method(")));
        let names = texts.iter().map(|t| text::file_name(&t.path)).collect();
        let mut forms: HashMap<(usize, &str), Vec<Span>> = HashMap::new();
        for (f, text) in &text_of {
            let mut paths: HashMap<&str, Vec<Id>> = HashMap::new();
            for id in graph.held(*f) {
                paths.entry(&graph.decl(id).path).or_default().push(id);
            }
            for (path, ids) in paths.into_iter().filter(|p| p.1.len() > 1) {
                forms.insert((*text, path), ids.into_iter().filter(|id| !alive[*id]).map(|id| (*text, graph.decl(id).span.0, graph.decl(id).span.1)).collect());
            }
        }
        let mut busy: HashMap<&str, usize> = HashMap::new();
        for (facts, _) in graph.files.iter().zip(loaded).filter(|(_, loaded)| **loaded) {
            *busy.entry(text::folder(&facts.path)).or_default() += 1;
        }
        Self { names, forms, busy, declared: Mutex::default(), lines: Mutex::default(), pages: Mutex::default(), doubts: Mutex::default(), comments: Mutex::default(), lists, built, slots, walks: walks::Walks::new(texts), graph, texts, text_of, file_of, mentions, strings, tests, alive, surely, loaded, layers, gems: gems(texts), modules: modules(texts), php: crate::php::Php::new(texts), kits: kept::kits(texts), stand_ins: kept::stand_ins(texts), pasted: pasted(texts), pastes: texts.iter().filter(|t| matches!(sci_langs::lang_of(&t.path, &t.text), Some(Lang::C | Lang::Cpp))).flat_map(|t| text::pastes(&t.text).into_iter().map(move |(before, fixed, line)| (before, fixed, t.path.clone(), line))).collect(), copied: jvm::copied(graph.files.iter().map(|f| f.path.as_str()), &texts.iter().flat_map(|t| jvm::makers(&t.path, &t.text)).collect()), runs: texts.iter().any(|t| !text::is_test(&t.path) && jvm::runs(&t.path, &t.text)), modded: graph.files.iter().any(|f| f.modules.iter().any(|m| jvm::game(m))) }
    }

    /// A file included between quotes that the project does not hold.
    fn missing<'t>(&self, source: &'t str) -> Option<&'t str> {
        let asked = source.lines().filter_map(|l| l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start().strip_prefix('"')?.split('"').next());
        asked.filter(|n| !n.ends_with("config.h")).find(|n| !self.names.contains(text::file_name(n)))
    }

    /// The same for a source, not a header.
    fn brought_whole<'t>(&self, source: &'t str) -> Option<&'t str> {
        let asked = source.lines().filter_map(|l| l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start().split(['"', '<', '>']).nth(1));
        asked.filter(|n| [".c", ".cc", ".cpp", ".cxx", ".ixx", ".cppm", ".ccm", ".cxxm", ".mxx", ".c++m"].iter().any(|e| n.ends_with(e))).find(|n| !self.names.contains(text::file_name(n)))
    }

    /// Is what makes the value of this constant a function of ours that adds to a list?
    fn kept_by_its_maker(&self, decl: &read::Decl, text: &str) -> bool {
        let value = text[decl.span.0 as usize..decl.span.1 as usize].split_once('=').map_or("", |v| v.1.trim_start());
        let Some((called, _)) = value.split_once('(').filter(|(c, _)| c.chars().all(|c| text::is_word(c) || c == '.')) else { return false };
        self.graph.named(called.rsplit('.').next().unwrap_or("")).filter(|m| self.graph.decl(*m).kind == "function").any(|m| {
            let (from, to) = self.graph.decl(m).span;
            let body = self.text_of.get(&self.graph.decls[m].0).map_or("", |t| &self.texts[*t].text[from as usize..to as usize]);
            [".push(", ".set(", ".add(", ".append(", ".register(", "] = "].iter().any(|w| body.contains(w))
        })
    }

    fn comments(&self, text: usize, lang: Lang) -> Arc<Vec<(usize, usize)>> {
        if let Some(known) = known(&self.comments).get(&text) {
            return known.clone();
        }
        let found = Arc::new(read::comments(lang, &self.texts[text].text));
        known(&self.comments).entry(text).or_insert(found).clone()
    }

    fn c(&self, id: Id) -> bool {
        matches!(self.graph.file(id).lang, Some(Lang::C | Lang::Cpp))
    }

    fn place(&self, at: (usize, usize)) -> String {
        let text = &self.texts[at.0];
        let mut lines = known(&self.lines);
        let lines = lines.entry(at.0).or_insert_with(|| text.text.bytes().zip(0..).filter(|(b, _)| *b == b'\n').map(|(_, at)| at).collect());
        format!("{}:{}", text.path, lines.partition_point(|end| *end < at.1) + 1)
    }

    /// The name where a declaration of this name gives it: any of them, or a dead one only.
    fn declared(&self, name: &'a str, all: &[(usize, usize)], dead: bool) -> Arc<HashSet<(usize, usize)>> {
        let find = || {
            let given = self.graph.named(name).filter(|d| !dead || !self.alive[*d] && !self.graph.decl(*d).test).filter_map(|d| {
                let (text, span) = (*self.text_of.get(&self.graph.decls[d].0)?, self.graph.decl(d).span);
                // In the order of the texts, then of the places.
                all.get(all.partition_point(|m| *m < (text, span.0 as usize))).filter(|m| m.0 == text && m.1 < span.1 as usize).copied()
            });
            Arc::new(given.collect())
        };
        if let Some(known) = known(&self.declared).get(&(name, dead)) {
            return known.clone();
        }
        let found = find();
        known(&self.declared).entry((name, dead)).or_insert(found).clone()
    }

    /// Is this word bound to another declaration of its name in its own file?
    fn bound(&self, id: Id, t: usize, at: usize) -> bool {
        let Some(f) = self.file_of.get(&t) else { return false };
        self.graph.named(&self.graph.decl(id).name).any(|d| {
            d != id && self.graph.decls[d].0 == *f && {
                let decl = self.graph.decl(d);
                decl.reach != Reach::Around || {
                    let around = self.graph.above(d).map_or((0, u32::MAX), |a| self.graph.decl(a).span);
                    (around.0..around.1).contains(&(at as u32))
                }
            }
        })
    }

    /// Where the word of this declaration stands, itself and what else is dead
    /// under the same name left out.
    fn mentioned(&self, id: Id, besides: &Gone, around: Span, tested: bool) -> Option<Mention> {
        let decl = self.graph.decl(id);
        let own = *self.text_of.get(&self.graph.decls[id].0)?;
        let folder = text::folder(&self.texts[own].path);
        let word = plain(&decl.name);
        let all = self.mentions.get(word)?;
        // Its other forms, in the same file, go with it.
        let forms = self.forms.get(&(own, decl.path.as_str())).map_or(&[][..], Vec::as_slice);
        let (declared, dead) = (self.declared(&decl.name, all, false), self.declared(&decl.name, all, true));
        let find = |strict: bool| all.iter().copied().find(|(t, at)| {
            let near = match decl.reach {
                // `#include "part.c"`: a static name may be used next door.
                Reach::File if self.c(id) => text::folder(&self.texts[*t].path) == folder || !self.declares(*t, &decl.name),
                // A name that the file keeps, and that another one writes without
            // declaring it: the reading may be wrong, except where the word
            // `private` was read.
                Reach::File => *t == own || !self.graph.file(id).lang.is_some_and(read::stated) && (text::compound(word) || self.glued(id, *t)) && !self.declares(*t, &decl.name),
                Reach::Around => *t == own && (self.graph.file(id).broken || self.graph.above(id).is_none_or(|a| (self.graph.decl(a).span.0..self.graph.decl(a).span.1).contains(&(*at as u32)))),
                Reach::Folder => text::folder(&self.texts[*t].path) == folder,
                Reach::Project => true,
            };
            let within = |(text, from, to): &Span| text == t && (*from..*to).contains(&(*at as u32));
            near && self.offered(id, *t, *at).is_none() && !(tested && self.in_test(*t, *at)) && !self.imported(*t, *at) && !self.another(id, *t, *at) && !dead.contains(&(*t, *at)) && !(strict && (declared.contains(&(*t, *at)) || self.bound(id, *t, *at))) && !within(&(own, decl.span.0, decl.span.1)) && !within(&around) && !forms.iter().any(within) && !besides.holds(*t, *at) && !self.only_a_word(id, *t, *at) && !(decl.reach == Reach::File && *t == own && self.only_said(id, own, *at + word.len()))
        });
        match find(true) {
            Some(at) => Some(Mention::Place(at)),
            None => find(false).map(|_| Mention::Elsewhere),
        }
    }

    /// `"Error"` beside a class kept inside another: a program reaches that class by its
    /// whole path, `Main$State$Error`, never by this word alone. Any other name in a
    /// string may be a call by name, and counts.
    fn only_a_word(&self, id: Id, t: usize, at: usize) -> bool {
        self.graph.inner_class(id) && whole_quoted(&self.texts[t].text, at)
    }

    /// Does this plain script use a name that nothing it can reach gives it? A tool may write both files one after the other.
    fn glued(&self, id: Id, t: usize) -> bool {
        let script = |f: usize| matches!(self.graph.files[f].lang, Some(Lang::JavaScript | Lang::TypeScript));
        let Some(f) = self.file_of.get(&t).copied().filter(|f| script(*f) && !self.graph.files[*f].modular) else { return false };
        let decl = self.graph.decl(id);
        script(self.graph.decls[id].0) && decl.kind == "function" && self.graph.files[f].uses.iter().any(|u| u.how == read::How::Bare && u.word == decl.name)
    }

    /// `// placed by locate, below`: a comment beside a name that its file keeps.
    /// With a call after it, it may be code that somebody set aside.
    fn only_said(&self, id: Id, text: usize, end: usize) -> bool {
        let source = &self.texts[text].text;
        !source[end..].starts_with('(') && self.graph.file(id).lang.is_some_and(|lang| read::comments(lang, source).iter().any(|(from, to)| (*from..*to).contains(&(end - 1))))
    }

    /// The word is written in other places, which speak of something else as far
    /// as can be told: of what?
    fn elsewhere(&self, id: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        let word = plain(&decl.name);
        let all = self.mentions.get(word)?;
        let mut left_out: HashSet<(usize, usize)> = HashSet::new();
        let mut others: Vec<Id> = Vec::new();
        for d in self.graph.named(&decl.name) {
            let Some(text) = self.text_of.get(&self.graph.decls[d].0) else { continue };
            let span = self.graph.decl(d).span;
            let mut inside = all.iter().filter(|(t, at)| t == text && (span.0..span.1).contains(&(*at as u32)));
            // Where it is declared; its own body does not count either.
            if self.graph.decl(d).path == decl.path && self.graph.decls[d].0 == self.graph.decls[id].0 { left_out.extend(inside) } else { left_out.extend(inside.next()) }
            if self.alive[d] && self.graph.decl(d).path != decl.path {
                others.push(d);
            }
        }
        let places: Vec<(usize, usize)> = all.iter().copied().filter(|m| !left_out.contains(m) && !self.imported(m.0, m.1)).collect();
        places.first()?;
        let (count, are) = if places.len() == 1 { ("the other".to_owned(), "is") } else { (format!("the {} other", places.len()), "are") };
        let same = |a: &str, b: &str| a.replace('_', "").eq_ignore_ascii_case(&b.replace('_', ""));
        let on = |(t, at): &(usize, usize), owner: &str| {
            let before = self.texts[*t].text[..*at].trim_end_matches(['.', '?', '!', '>', '-', ':']);
            before.len() < *at && text::words(before.get(before.len().saturating_sub(120)..).unwrap_or("")).last().is_some_and(|(_, w)| before.ends_with(w) && same(w, owner))
        };
        for owner in others.iter().filter_map(|d| self.graph.above(*d)).map(|a| self.graph.decl(a).name.as_str()) {
            if places.iter().all(|p| on(p, owner)) {
                return Some(format!("nothing uses this one: {count} `{word}` {are} on `{owner}`"));
            }
        }
        others.dedup_by_key(|d| &self.graph.decl(*d).path);
        // A word under another holder, or whole in a string, speaks of something else: not worth a place.
        let places: Vec<(usize, usize)> = if others.is_empty() { places.into_iter().filter(|m| !self.another(id, m.0, m.1) && !self.only_a_word(id, m.0, m.1)).collect() } else { places };
        let first = *places.first()?;
        Some(match others.first() {
            Some(other) => format!("nothing was found to use this one: {count} `{word}` may be `{}`{}", self.graph.decl(*other).path, if others.len() > 1 { format!(" or {} more of that name", others.len() - 1) } else { String::new() }),
            None => format!("nothing was found to use it, but the word `{word}` is also at {}{}", self.place(first), if places.len() > 1 { format!(" and {} more", places.len() - 1) } else { String::new() }),
        })
    }

    /// The item of a list that offers this declaration again, when no other of its
    /// name is alive: that list uses nothing.
    fn offered(&self, id: Id, t: usize, at: usize) -> Option<(usize, usize)> {
        let list = self.lists.get(&t)?.iter().find(|l| (l.0..l.1).contains(&at))?;
        let decl = self.graph.decl(id);
        let family = |d: Id| self.graph.file(d).lang.map(Lang::family);
        let other = self.graph.named(&decl.name).any(|d| d != id && self.alive[d] && family(d) == family(id) && self.graph.decl(d).parent == NONE);
        let same = self.file_of.get(&t).and_then(|f| self.graph.files[*f].lang).map(Lang::family) == family(id);
        if other || !same || decl.parent != NONE || decl.member {
            return None;
        }
        crate::offers::item(&self.texts[t].text, *list, at, &decl.name)
    }

    /// Its name in these lists.
    fn offers(&self, id: Id) -> Vec<(String, u32, u32)> {
        let all = self.mentions.get(plain(&self.graph.decl(id).name)).into_iter().flatten();
        all.filter_map(|(t, at)| self.offered(id, *t, *at).map(|i| (self.texts[*t].path.clone(), i.0 as u32, i.1 as u32))).collect()
    }

    /// `/** For the tests. */`, `_resetCache`
    fn for_tests(&self, id: Id) -> bool {
        let name = self.graph.decl(id).name.trim_start_matches('_').to_ascii_lowercase();
        self.says_test(id) || ["reset", "mock", "fake", "stub"].iter().any(|w| name.starts_with(w))
    }

    fn says_test(&self, id: Id) -> bool {
        let decl = self.graph.decl(id);
        let Some(text) = self.text_of.get(&self.graph.decls[id].0) else { return false };
        let page = self.page(*text);
        let lines = &page.lines[..page.lines.len().min(decl.line as usize)];
        let above = lines.iter().rev().skip(1).take(6).take_while(|l| ["//", "#", "*", "/*", "@", "["].iter().any(|m| l.trim_start().starts_with(m)));
        above.flat_map(|l| text::words(l)).any(|(_, w)| matches!(w.to_ascii_lowercase().as_str(), "test" | "tests" | "testing" | "visiblefortesting" | "testonly"))
    }

    fn in_test(&self, t: usize, at: usize) -> bool {
        self.tests.get(&t).is_some_and(|spans| spans.iter().any(|(from, to)| (*from..*to).contains(&(at as u32))))
    }

    /// On a line of Java or Kotlin that imports it: the line goes with it, and is no use.
    fn imported(&self, t: usize, at: usize) -> bool {
        let read = self.file_of.get(&t).map(|f| &self.graph.files[*f]).filter(|f| matches!(f.lang, Some(Lang::Java | Lang::Kotlin)) && !f.broken);
        let text = &self.texts[t].text[..at];
        read.is_some() && text[text.rfind('\n').map_or(0, |n| n + 1)..].starts_with("import ")
    }

    fn declares(&self, t: usize, name: &str) -> bool {
        self.graph.named(name).any(|d| self.text_of.get(&self.graph.decls[d].0) == Some(&t))
    }

    /// The other names that a method answers to: a property, a field.
    fn as_property(&self, id: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        let lang = self.graph.file(id).lang?;
        if !(decl.member && decl.public || lang == Lang::Ruby && decl.kind == "class" || lang == Lang::Go && decl.public) {
            return None;
        }
        let home = &self.texts[*self.text_of.get(&self.graph.decls[id].0)?].text;
        frames::reached_as(lang, &decl.name).iter().find_map(|word| {
            // A class that has the property too: `->limit` is that one, except in a page.
            let field = text::words(home).any(|(at, w)| w.strip_prefix('$') == Some(word) && ["private", "protected", "public", "var"].iter().any(|m| home[home[..at].rfind('\n').map_or(0, |n| n + 1)..at].contains(m)));
            let at = self.mentions.get(word.as_str())?.iter().filter(|(t, at)| !self.in_test(*t, *at)).find(|(t, at)| {
                let text = &self.texts[*t].text;
                let (before, after) = (&text[..*at], text[at + word.len()..].trim_start());
                match lang {
                    // `$this->limit`, not `$this->limit = …` alone, and `item.limit` in a page.
                    Lang::Php => (before.ends_with("->") && !field || before.ends_with('.') && page(&self.texts[*t].path)) && !after.starts_with('(') && after.starts_with('=') == decl.name.starts_with("set"),
                    Lang::Go => after.starts_with('(') && [".kt", ".java", ".swift", ".m", ".mm"].iter().any(|e| self.texts[*t].path.ends_with(e)),
                    Lang::Java => before.ends_with('.') && !after.starts_with('(') && [".kt", ".kts", ".groovy", ".gradle", ".html", ".xhtml", ".jsp", ".ftl", ".ftlh", ".peb", ".jte"].iter().any(|e| self.texts[*t].path.ends_with(e)),
                    Lang::Ruby => before.ends_with(':') || after.starts_with(':'),
                    _ => before.trim_end_matches([' ', '\t']).ends_with('\n') && after.starts_with(['=', ':']) && after.lines().next().is_some_and(|l| l.contains("Field")),
                }
            })?;
            Some(format!("{} has `{word}`, which may call it", self.place(*at)))
        })
    }

    /// Is what stands before this word the holder of another declaration of
    /// the same name: `OtherVm.OtherState.Error`, not `MainVm.UiState.Error`.
    /// A variable of known type, or a value made in place, tells its type the same way.
    fn other_holder(&self, id: Id, t: usize, at: usize) -> bool {
        let text = &self.texts[t].text;
        let before = &text[..at];
        if !before.ends_with(['.', ':']) && !before.ends_with("->") {
            return false;
        }
        let bytes = before.as_bytes();
        let end = if before.ends_with("->") { before.len() - 2 } else { before.len() - 1 };
        let mut start = end;
        while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || matches!(bytes[start - 1], b'_' | b'.' | b':' | b'$')) {
            start -= 1;
        }
        let qualifier = before[start..end].trim_end_matches(':');
        if !self.graph.holder_ok(id, qualifier, false) {
            return true;
        }
        let Some(facts) = self.file_of.get(&t).map(|f| &self.graph.files[*f]) else { return false };
        if !qualifier.contains(['.', ':']) && !qualifier.is_empty() {
            if let Some(ty) = read::typed_at(&facts.typed, qualifier, at as u32) {
                return !self.graph.holder_ok(id, &ty, false);
            }
        }
        let name = plain(&self.graph.decl(id).name);
        facts.receivers.iter().any(|(from, to, held, ty)| *from as usize <= at && at < *to as usize && held.trim_start_matches('$') == name && !self.graph.holder_ok(id, ty, false))
    }

    /// Is this word something else: the path of the file in `export * from
    /// "./Name"`, or a name that the other file declares for itself?
    fn another(&self, id: Id, t: usize, at: usize) -> bool {
        if self.other_holder(id, t, at) {
            return true;
        }
        let facts = self.graph.file(id);
        let text = &self.texts[t].text;
        // `IsJson` of a script is not the one of the server.
        let family = |d: Id| self.graph.file(d).lang.map(Lang::family);
        let place = self.file_of.get(&t).map(|f| &self.graph.files[*f]);
        let there = place.and_then(|f| f.lang).map(Lang::family);
        // A fake of its tests is what stands for ours.
        let real = |d: Id| place.is_some_and(|f| f.test) || !self.graph.decl(d).test && !self.graph.file(d).test;
        if there.is_some_and(|l| Some(l) != family(id) && !matches!(l, Lang::C | Lang::Cpp)) && self.graph.named(&self.graph.decl(id).name).any(|d| family(d) == there && real(d)) {
            return true;
        }
        if !facts.lang.is_some_and(read::binds) || self.text_of.get(&self.graph.decls[id].0) == Some(&t) {
            return false;
        }
        let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let name = plain(&self.graph.decl(id).name);
        if text::stem(&facts.path) == name && text[start..].starts_with("export * from") && text[..at].ends_with('/') {
            return true;
        }
        let own = |d: Id| self.text_of.get(&self.graph.decls[d].0) == Some(&t) && self.graph.file(d).lang.map(Lang::family) == facts.lang.map(Lang::family);
        self.graph.named(&self.graph.decl(id).name).any(|d| d != id && own(d) && self.graph.decl(d).reach == Reach::Around && {
            let around = self.graph.above(d).map_or((0, u32::MAX), |a| self.graph.decl(a).span);
            (around.0..around.1).contains(&(at as u32))
        })
    }

    /// `literal("TradeTable.java", "HANDLES = Set.of")`: a script that reads the source.
    fn searched(&self, id: Id) -> Option<String> {
        let own = self.text_of.get(&self.graph.decls[id].0)?;
        let file = text::file_name(&self.texts[*own].path);
        let lang = self.graph.file(id).lang.map(Lang::family);
        let name = &self.graph.decl(id).name;
        let other = |m: &&(usize, usize)| {
            let text = &self.texts[m.0];
            // `literal(RATES, "OLD_ONES =")`: the file is said elsewhere.
            m.0 != *own && matches!(text.what, What::Code | What::Uses) && text.text[..m.1].ends_with(['"', '\'']) && (text::compound(name) || self.near(**m, file))
                && sci_langs::lang_of(&text.path, &text.text).is_some_and(|l| Some(l.family()) != lang) && !self.declares(m.0, name)
        };
        self.mentions.get(plain(&self.graph.decl(id).name))?.iter().find(other).map(|m| self.place(*m))
    }

    /// Does the line of this place, or the one before, write this file?
    fn near(&self, (t, at): (usize, usize), file: &str) -> bool {
        let text = &self.texts[t].text;
        let from = text[..at].rfind('\n').map_or(0, |n| text[..n].rfind('\n').map_or(0, |n| n + 1));
        let to = text[at..].find('\n').map_or(text.len(), |n| at + n);
        text[from..to].match_indices(file).any(|(i, _)| !text[..from + i].ends_with(text::is_word))
    }

    fn walked(&self, id: Id) -> Option<String> {
        let facts = self.graph.file(id);
        let decl = self.graph.decl(id);
        let owner = self.graph.above(id).map(|a| self.graph.decl(a).name.as_str());
        let lang = facts.lang?;
        self.walks.reaches(lang, &facts.path, owner.or(Some(&decl.name)), &decl.name).or_else(|| {
            // A base that goes through its own methods finds those of the classes under it.
            let mut waiting = vec![self.graph.above(id).filter(|_| decl.member)?];
            let mut seen = HashSet::new();
            while let Some(class) = waiting.pop() {
                for base in self.graph.decl(class).bases.iter().flat_map(|b| self.graph.named(b)).filter(|b| self.graph.file(*b).lang == Some(lang) && matches!(self.graph.decl(*b).kind, "class" | "type")) {
                    if seen.insert(base) {
                        if let Some(why) = self.walks.of_file(&self.graph.file(base).path) {
                            return Some(why);
                        }
                        waiting.push(base);
                    }
                }
            }
            None
        })
    }

    /// A name that who installs the package can ask for, itself or by the class that holds it.
    fn given(&self, id: Id) -> bool {
        self.graph.outside.shipped.holds(&self.graph.file(id).path) && self.open(id)
    }

    /// A name of a script that code of another project could take, if it had the file.
    fn open(&self, id: Id) -> bool {
        let decl = self.graph.decl(id);
        let script = self.graph.file(id).lang.map(Lang::family) == Some(Lang::TypeScript);
        script && decl.public && !decl.test && !matches!(decl.reach, Reach::Around | Reach::File) && self.graph.file(id).modular && self.graph.above(id).is_none_or(|a| self.open(a))
    }

    /// What code outside could do with this one, by its package.
    fn outside(&self, finding: &Finding) -> Option<&'static str> {
        let shipped = &self.graph.outside.shipped;
        let why = if shipped.holds(&finding.path) { GIVEN } else if shipped.may_hold(&finding.path) { MAYBE } else { return None };
        let open = match (finding.id, finding.file) {
            (Some(id), _) => self.open(id),
            (None, Some(file)) => self.graph.held(file).any(|id| self.graph.decl(id).parent == NONE && self.open(id)),
            _ => false,
        };
        open.then_some(why)
    }

    /// The first base of its class that is not here and may call it, where a base can.
    /// There, a private method is out of reach of its base. In C++ the section
    /// that holds it says which: `private:` or the class default.
    fn follows(&self, id: Id, class: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        let facts = self.graph.file(id);
        let lang = facts.lang?;
        let own = *self.text_of.get(&self.graph.decls[id].0)?;
        let text = &self.texts[own].text;
        let page = self.page(own);
        let lines = &page.lines[..page.lines.len().min(decl.line as usize)];
        let owner = self.graph.decl(class);
        let line = text.lines().nth(owner.line as usize - 1).unwrap_or("");
        let mut sealed = self.graph.closed(id);
        if lang == Lang::Cpp && self.graph.decls[class].0 == self.graph.decls[id].0 {
            let mut access: Option<bool> = None;
            for (_i, l) in lines.iter().enumerate().rev().take_while(|(i, _)| *i + 1 >= owner.line as usize) {
                let word = l.trim_start();
                for label in ["private", "protected", "public"] {
                    if word.strip_prefix(label).is_some_and(|r| r.trim_start().starts_with(':')) {
                        access = Some(label == "private");
                        break;
                    }
                }
                if access.is_some() {
                    break;
                }
            }
            sealed |= access.unwrap_or_else(|| !text::words(line).any(|(_, w)| w == "struct"));
        }
        self.graph.foreign(class).filter(|b| !sealed && !frames::known_base(lang.family(), b, &decl.name, &facts.path))
    }

    /// A module its class takes in that is not here: `include External`.
    fn takes_in(&self, id: Id, class: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        if decl.kind != "function" || self.graph.file(id).lang != Some(Lang::Ruby) {
            return None;
        }
        let own = *self.text_of.get(&self.graph.decls[id].0)?;
        let owner = self.graph.decl(class);
        let run = loose(self.texts[own].text.get(owner.span.0 as usize..owner.span.1 as usize)?);
        run.iter().filter_map(|l| ["include ", "extend ", "prepend "].iter().find_map(|m| l.strip_prefix(m))).flat_map(|l| l.split('#').next().unwrap_or("").split(',')).map(str::trim).find(|m| {
            m.starts_with(|c: char| c.is_uppercase() || c == ':') && !frames::plain_mixin(m) && text::words(m).last().is_some_and(|w| !self.modules.contains(w.1))
        }).map(|m| m.to_owned())
    }

    /// Why a method that only tests name is not only for them: a parent that is not here may call it.
    fn parent_why(&self, id: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        if !decl.member || decl.kind != "function" {
            return None;
        }
        let class = self.graph.above(id).filter(|c| matches!(self.graph.decl(*c).kind, "class" | "type"))?;
        if let Some(mixin) = self.takes_in(id, class) {
            return Some(format!("its class takes in {mixin}, which is not here and may call it"));
        }
        let java = self.graph.file(id).lang.map(Lang::family) == Some(Lang::Java);
        if let Some(base) = self.graph.mixed_with(class).filter(|_| !(java && self.graph.closed(id))) {
            return Some(format!("another class takes it together with {base}, which is not here and may call it"));
        }
        self.follows(id, class).map(|base| format!("its class follows {base}, which is not here and may call it"))
    }

    /// A chain takes the certainty of its top: what a doubtful one alone names is doubtful too.
    fn chain_doubtful(&self, found: &mut [Finding]) {
        let at: HashMap<String, usize> = found.iter().enumerate().filter(|(_, f)| f.group != "chain" || f.used_by.is_some()).map(|(i, f)| (format!("{}:{} {}", f.path, f.line, f.name), i)).collect();
        let mut waiting: Vec<(usize, usize)> = found.iter().enumerate().filter(|(_, f)| f.group == "chain").filter_map(|(i, f)| Some((i, *at.get(f.used_by.as_ref()?)?))).collect();
        loop {
            let (now, later): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(_, top)| found[*top].group == "doubtful");
            if now.is_empty() {
                return;
            }
            for (i, top) in now {
                let top = &found[top];
                let reason = top.check.first().unwrap_or(&top.why);
                let why = format!("only {}:{} {} names it, which is itself doubtful: {}", top.path, top.line, top.name, reason.rsplit(": ").next().unwrap_or(reason));
                let it = &mut found[i];
                (it.why, it.group, it.safe, it.used_by) = (why, "doubtful", false, None);
            }
            waiting = later;
        }
    }

    /// `docs/design/Sketch.kt`: code there for people, that no build file names
    /// and that nothing outside of the documentation imports.
    fn sketch(&self, id: Id) -> bool {
        let decl = self.graph.decl(id);
        if decl.parent != NONE {
            return false;
        }
        let facts = self.graph.file(id);
        let under_docs = |path: &str| path.split('/').any(|d| matches!(d.to_ascii_lowercase().as_str(), "docs" | "doc"));
        if !under_docs(&facts.path) {
            return false;
        }
        let is_build = |path: &str| {
            let name = text::file_name(path).to_ascii_lowercase();
            name == "build"
                || name.starts_with("build.")
                || name.contains(".build.")
                || name == "cmakelists.txt"
                || name.starts_with("makefile")
                || name.ends_with(".mk")
                || name.ends_with(".gradle")
                || name.ends_with(".gradle.kts")
                || name.ends_with(".toml")
                || name.starts_with("tsconfig")
                || matches!(name.as_str(), "pom.xml" | "sconstruct" | "workspace")
                || name.starts_with("workspace.")
        };
        let file = text::file_name(&facts.path);
        let folder = text::folder(&facts.path);
        let named_by_build = self.texts.iter().any(|t| t.path.as_str() != facts.path.as_str() && is_build(&t.path) && (t.text.contains(&facts.path) || t.text.contains(file) || !folder.is_empty() && t.text.contains(folder)));
        if named_by_build {
            return false;
        }
        !self.mentions.get(plain(&decl.name)).into_iter().flatten().any(|(t, _)| {
            let path = &self.texts[*t].path;
            path != &facts.path && !under_docs(path) && self.texts[*t].what == What::Code
        })
    }

    /// Signs, around a declaration that nothing names, that something else may
    /// come for it.
    fn doubt(&self, id: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        let facts = self.graph.file(id);
        let own = *self.text_of.get(&self.graph.decls[id].0)?;
        let (text, page) = (&self.texts[own].text, self.page(own));
        let lines = &page.lines[..page.lines.len().min(decl.line as usize)];
        // Its marks and the comment just above it.
        let mut from = decl.lines.0.min(decl.line) as usize - 1;
        while from > 0 && ["//", "#", "*", "/*", "@", "["].iter().any(|m| lines[from - 1].trim_start().starts_with(m)) {
            from -= 1;
        }
        let head = &lines[from..];
        let kept = ["dead_code", "maybe_unused", "unused", "Unused", "UNUSED", "noqa", "U1000", "public API", "@api", "pragma: no cover"];
        // Of its own line, what is said beside it: its name and its body are no mark.
        let start = lines[lines.len() - 1].as_ptr() as usize - text.as_ptr() as usize;
        let beside = facts.lang.map_or_else(String::new, |lang| beside(&self.comments(self.text_of[&self.graph.decls[id].0], lang), text, start, lines[lines.len() - 1], plain(&decl.name)));
        let head: Vec<&str> = head[..head.len() - 1].iter().copied().chain([beside.as_str()]).collect();
        let head = &head[..];
        if let Some(mark) = head.iter().find_map(|l| kept.iter().find(|k| l.contains(**k))) {
            return Some(format!("a mark beside it says `{mark}`: it is kept on purpose"));
        }
        // `static final String GOAL = "goal"; // reserved`: on its own line too.
        if decl.kind == "constant" && lines[lines.len() - 1].to_lowercase().split_once("//").is_some_and(|(_, said)| said.trim_start().starts_with("reserved")) {
            return Some("its comment says `reserved`: it is kept on purpose".into());
        }
        if let Some(mark) = kept_on_purpose(head, facts.lang.map_or("", |lang| docstring(lang, text.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or("")))) {
            return Some(format!("its comment says `{mark}`: it is kept on purpose"));
        }
        if self.given(id) {
            return Some(GIVEN.into());
        }
        if kept::of_kit(&self.kits, &facts.path) {
            return Some(KIT.into());
        }
        if self.sketch(id) {
            return Some("it stands in the documentation".into());
        }
        if let Some(mark) = kept::quoted(text, decl.span.0 as usize, decl.span.1 as usize) {
            return Some(format!("`{mark}` says that a page quotes it"));
        }
        if kept::recommended(text, plain(&decl.name), (decl.span.0 as usize, decl.span.1 as usize), &head[..head.len().saturating_sub(1)]) {
            return Some("a comment tells people to call it".into());
        }
        if kept::to_finish(&facts.path) {
            return Some("among exercises, templates or examples: its readers may finish it".into());
        }
        if decl.parent == NONE && kept::stays_importable(&lines[..lines.len() - 1]) {
            return Some("a comment above it says that it stays for those who import it".into());
        }
        let lang = facts.lang?;
        // `Outer::Inner::printError`, where `Inner` is a namespace: a free function, not a method without its class.
        let free = lang == Lang::Cpp && decl.member && decl.kind == "function" && self.graph.above(id).is_none() && self.graph.namespace_owner(id);
        if lang == Lang::Python && decl.kind == "constant" && self.graph.above(id).map(|a| self.graph.decl(a)).is_some_and(|c| c.bases.iter().any(|b| b.ends_with("Enum") || b.ends_with("Flag") || b.ends_with("Choices")) && kept::made_from_data(self.texts, &c.name)) {
            return Some("a value of an enumeration that data may name".into());
        }
        if (matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) || lang.family() == Lang::Java && decl.public) && kept::answers_for_others(&facts.path) || lang == Lang::Python && self.stand_ins.iter().any(|s| facts.path.starts_with(s.as_str())) {
            return Some("its file stands in for something else, which chose what it offers".into());
        }
        if decl.kind == "constant" && decl.parent == NONE && table(lang, text, maker(text, decl)) {
            return Some("a part of the database: its migrations are made from it".into());
        }
        if lang == Lang::Python && decl.kind == "class" && text.get(decl.span.0 as usize..decl.span.1 as usize).is_some_and(|t| t.contains("__tablename__")) {
            return Some("a table of the database: its migrations are made from it".into());
        }
        // `const _game = new Phaser.Game(config);`: nobody needs the name, the program needs the call.
        let kept = decl.reach == Reach::File || !matches!(lang, Lang::JavaScript | Lang::TypeScript) && !self.loaded[self.graph.decls[id].0];
        if decl.kind == "constant" && decl.effect && decl.parent == NONE && kept && frames::starts(maker(text, decl)) {
            return Some("nothing reads its value, but what makes it may be what the program starts".into());
        }
        // `const Card = defineCard({…})`, where `defineCard` puts it in a list of ours.
        if decl.kind == "constant" && decl.effect && self.kept_by_its_maker(decl, text) {
            return Some("its value is made by a function that keeps what it makes".into());
        }
        // `#include "Filter.cpp"` of another project, then what it expects of its host.
        if matches!(lang, Lang::C | Lang::Cpp) && (!decl.member || free) && decl.reach == Reach::Project {
            if let Some(source) = page.brought {
                return Some(format!("its file includes {source}, which is not here and may use it"));
            }
        }
        // There, `public` is written for other modules only.
        if lang == Lang::Swift && decl.public && !decl.internal {
            if let Some(page) = kept::told(self.texts, plain(&decl.name)) {
                return Some(format!("public, and {page} tells people about it"));
            }
        }
        if let Some(why) = self.walked(id) {
            return Some(why);
        }
        if let Some(place) = self.searched(id) {
            return Some(format!("{place} names it and its file: it may read it there"));
        }
        // `onPluggableAuthUserAuthorization`, with `PluggableAuthUserAuthorization` in a setting: a framework calls it for that word.
        if decl.member && decl.kind == "function" {
            if let Some(word) = frames::handler_word(&decl.name) {
                if let Some((t, at)) = self.mentions.get(word).and_then(|m| m.iter().find(|(t, _)| self.texts[*t].what != What::Code).copied()) {
                    return Some(format!("{} names `{word}`: a framework may call this method for that name", self.place((t, at))));
                }
            }
        }
        if decl.name.starts_with("test_") && decl.kind == "function" {
            return Some("a runner of tests goes by such names".into());
        }
        // `// ParamsFilter implements gorm.ParamsFilter`
        if decl.member && head.iter().any(|l| ["//", "#", "*", "/*"].iter().any(|m| l.trim_start().starts_with(m)) && ["implements ", "Implements ", "satisfies ", "overrides "].iter().any(|w| l.contains(w))) {
            return Some("its comment says that it answers something".into());
        }
        if matches!(lang, Lang::C | Lang::Cpp) {
            if lang == Lang::Cpp && decl.kind == "constant" && !decl.member {
                if let Some(why) = self.ctor_why(id, text, own) {
                    return Some(why);
                }
            }
            if from > 0 && text::words(lines[from - 1]).any(|(_, w)| w.contains("UNUSED")) {
                return Some("a mark beside it says that it is known to be unused".into());
            }
            // `static void left(int a) __attribute__((unused));`
            let marked = |(t, at): &(usize, usize)| {
                let line = self.texts[*t].text[*at..].split([';', '{']).next().unwrap_or("");
                line.contains("__unused") || line.contains("((unused") || line.contains("G_GNUC_UNUSED")
            };
            if self.mentions.get(plain(&decl.name)).is_some_and(|m| m.iter().any(marked)) {
                return Some("a mark on it says that it is known to be unused".into());
            }
            // `visit(&walk)` inside `walk`: the reading of where it ends may be wrong.
            let itself = |(t, at): &(usize, usize)| Some(t) == self.text_of.get(&self.graph.decls[id].0) && (decl.span.0 as usize..decl.span.1 as usize).contains(at);
            let handed = |(_, at): &(usize, usize)| text[..*at].ends_with('&') && !text[at + decl.name.len()..].trim_start().starts_with('(');
            if self.mentions.get(plain(&decl.name)).is_some_and(|m| m.iter().filter(|m| itself(m)).any(handed)) {
                return Some("its own lines hand it over: where it ends is not sure".into());
            }
            // `struct _Page`: the macros of GObject write the underscore.
            if let Some(bare) = underlined(decl) {
                if self.graph.outside.told.contains_key(bare) || self.mentions.get(bare).into_iter().flatten().any(|(t, _)| self.texts[*t].what == What::Code) {
                    return Some(format!("macros may write `_` before {bare}"));
                }
            }
            if decl.member && decl.name.ends_with("Event") && lines[lines.len() - 1].contains("Event *") {
                return Some("an event that Qt sends".into());
            }
            // `static int strip(Object *o, …);` and `#include "object-glue.h"`, which the build writes.
            if decl.reach == Reach::File && self.graph.named(&decl.name).any(|d| self.graph.decls[d].0 == self.graph.decls[id].0 && self.graph.decl(d).promise) {
                if let Some(missing) = self.missing(text) {
                    return Some(format!("its file includes {missing}, which is not here and may call it"));
                }
            }
            // `ncurses-fake.c`: what it stands for is called by the others.
            let stands = |w: &str| matches!(w, "fake" | "fakes" | "stub" | "stubs" | "shim" | "shims" | "dummy" | "mock" | "compat" | "polyfill" | "replacement");
            if (!decl.member || free) && decl.reach == Reach::Project && facts.path.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(stands) {
                return Some("its file stands in for a library, which others call".into());
            }
        }
        if matches!(lang, Lang::C | Lang::Cpp) && decl.kind == "function" && (!decl.member || free) && decl.reach == Reach::Project {
            // The usual case is a word in a header: without it, someone else announces it.
            let unnamed = page.unnamed <= decl.span.0 as usize;
            let header = matches!(facts.path.rsplit('.').next(), Some("h" | "hpp" | "hh" | "hxx" | "inl" | "ipp" | "tcc" | "inc"));
            let mut bodies: Vec<usize> = self.graph.named(&decl.name).filter(|d| !self.graph.decl(*d).promise && !self.graph.decl(*d).member && self.graph.decl(*d).reach == Reach::Project).map(|d| self.graph.decls[d].0).collect();
            bodies.dedup();
            let announced = self.graph.named(&decl.name).any(|d| self.graph.decl(d).promise);
            if !unnamed && !header && !announced {
                return Some("no header here announces it: a library or a loader may ask for it".into());
            }
            if !unnamed && lang == Lang::C && bodies.len() > 1 {
                return Some("several files define it: each may stand for the one of a library".into());
            }
            if let Some((idle, all)) = self.layers.get(&self.graph.decls[id].0).filter(|_| !unnamed) {
                return Some(format!("{idle} of the {all} function{} of this file {} no caller here: what calls them may stand elsewhere", if *all == 1 { "" } else { "s" }, if *idle == 1 { "has" } else { "have" }));
            }
        }
        if lang == Lang::Go && decl.public && text::folder(&facts.path).split('/').any(|d| matches!(d, "pkg" | "client" | "sdk")) && !facts.path.split('/').any(|d| d == "internal") {
            return Some("in a package that other modules import by custom".into());
        }
        if lang == Lang::Go {
            if let Some(tag) = left_out(text) {
                return Some(format!("its file is left out of the usual build: `{tag}`"));
            }
        }
        if lang == Lang::Rust && decl.reach == Reach::Project && self.built.iter().any(|b| facts.path.starts_with(b.as_str())) {
            return Some("its package includes code that the build writes, which may call it".into());
        }
        if lang == Lang::Cpp && decl.member && self.slots {
            let told = |(t, at): &(usize, usize)| in_slots(&self.texts[*t].text[..*at]);
            if self.mentions.get(plain(&decl.name)).is_some_and(|m| m.iter().any(told)) {
                return Some("a slot, and code here goes through the slots by their names".into());
            }
        }
        // `G_DEFINE_TYPE(Shelf, shelf, …)` calls `shelf_init` and `shelf_class_init`.
        if matches!(lang, Lang::C | Lang::Cpp) && text.contains("G_DEFINE") && ["_init", "_finalize", "_get_type", "_get_instance_private"].iter().any(|e| decl.name.ends_with(e)) {
            return Some("a macro of its file makes this name".into());
        }
        if lang.family() == Lang::Java {
            if self.copied[self.graph.decls[id].0] {
                return Some("its package is that of another project, which it was copied from".into());
            }
            if decl.public && !decl.internal && !self.runs {
                return Some("nothing here starts by itself: others may call what is public".into());
            }
            if decl.public && self.modded {
                return Some("in a mod: the game, its loader or another mod may come for it".into());
            }
            if decl.effect && decl.kind == "constant" {
                return Some("its value is made by a call, which may register it".into());
            }
            // MapStruct writes a class that calls them for the types they take.
            if self.graph.above(id).is_some_and(|a| self.graph.decl(a).root.as_deref() == Some("marked `Mapper`")) {
                return Some("the class that a tool writes from this one may call it".into());
            }
            // What drives it stands outside of the project.
            if lang == Lang::Java && self.says_test(id) {
                return Some("it says that it is there for the tests".into());
            }
            if decl.public && !decl.internal && text::folder(&facts.path).split('/').any(|d| matches!(d, "api" | "sdk" | "spi")) {
                return Some("in a package that others are meant to call".into());
            }
            // `CartRepositoryImpl` goes with `CartRepository`, by its name alone.
            if decl.kind == "class" && decl.name.strip_suffix("Impl").is_some_and(|n| self.graph.named(n).next().is_some()) {
                return Some("a framework may find it by its name".into());
            }
        }
        let top = decl.parent == NONE && !decl.member;
        // A page that opens the file by its name is itself searched for the word.
        let opened = || {
            let file = text::file_name(&facts.path);
            self.mentions.get(text::stem(file)).into_iter().flatten().any(|(t, at)| self.texts[*t].text[*at..].starts_with(file))
        };
        if read::binds(lang) && top && decl.reach == Reach::Project && !self.loaded[self.graph.decls[id].0] && (facts.quiet || decl.kind == "constant") && !opened() && !self.graph.held(self.graph.decls[id].0).any(|d| self.alive[d]) {
            return Some("no file loads this one: what opens it may look for the name".into());
        }
        // A header says what the definition does not: `bool nativeEvent(…) override;`.
        if decl.member && !free && lang == Lang::Cpp {
            let word = plain(&decl.name);
            let said = self.mentions.get(word).into_iter().flatten().any(|(t, at)| {
                let text = &self.texts[*t].text;
                let line = &text[text[..*at].rfind(['\n', ';']).map_or(0, |n| n + 1)..];
                let line = &line[..line.find(';').unwrap_or(line.len()).min(line.len())];
                ["override", "OVERRIDE", "virtual", "Q_INVOKABLE", "final"].iter().any(|w| text::words(line).any(|(_, l)| l.contains(w)))
            });
            if said {
                return Some("it replaces a method of its base, or may be replaced".into());
            }
            if self.graph.above(id).is_none() {
                return Some("its class was not found".into());
            }
        }
        // `super().close()` inside `close`: the base has it, and calls it.
        if decl.member && decl.kind == "function" && calls_its_base(lang, &decl.name, &text[decl.span.0 as usize..decl.span.1 as usize]) {
            return Some("it calls the method of its base that it takes the place of".into());
        }
        // `class FastImage` where the project asks for the gem `fastimage`.
        if lang == Lang::Ruby && self.gems.contains(&decl.path.split(['.', ':']).next().unwrap_or("").to_lowercase()) {
            return Some("it adds to a class of a gem, which may call it".into());
        }
        // `on_send` in three classes, and nobody to call it: a name that they
        // did not choose.
        if decl.member && decl.kind == "function" && matches!(lang.family(), Lang::Ruby | Lang::Python | Lang::Php | Lang::JavaScript | Lang::TypeScript) {
            let others = self.graph.named(&decl.name).filter(|d| {
                let other = self.graph.decl(*d);
                other.member && other.kind == "function" && !other.promise && !other.test && self.graph.above(*d) != self.graph.above(id) && self.graph.file(*d).lang.map(Lang::family) == Some(lang.family())
            });
            let classes: HashSet<Option<Id>> = others.map(|d| self.graph.above(d)).collect();
            if !classes.is_empty() && !self.surely.contains(&id) {
                return Some(format!("{} classes have a method of this name and nobody here calls it: something else may ask for it", classes.len() + 1));
            }
        }
        let class = self.graph.above(id).filter(|c| decl.member && matches!(self.graph.decl(*c).kind, "class" | "type"));
        if lang == Lang::Php {
            let owner = class.map(|c| self.graph.decl(c));
            let ours = |name: &str| self.graph.named(name).next().is_some();
            if let Some(why) = self.php.doubt(&facts.path, text, decl, owner.map(|o| o.name.as_str()), ours) {
                return Some(why);
            }
        }
        if lang == Lang::Ruby && decl.member {
            let blocks = around(lines);
            let nearest = blocks.first().copied().unwrap_or("");
            let shared = (class.is_none() || nearest.starts_with("module ")) && !lines[lines.len() - 1].contains("self.");
            // `included do`: written here, and a method of those that take the module.
            let lent = nearest.starts_with("included do") || nearest.starts_with("class_methods do") || nearest.starts_with("module ClassMethods");
            // `Other.prepend(Mine)`: a method of a module may replace another.
            if (shared || lent) && !facts.path.split('/').any(|d| d == "helpers") {
                return Some("it stands in a module, which another class may take".into());
            }
        }
        // `bin/rails`: `APP_PATH = …`, and `require "rails/commands"` reads it.
        if lang == Lang::Ruby && class.is_none() && decl.kind == "constant" && text.starts_with("#!") {
            return Some("a script: what it loads may read it".into());
        }
        if lang == Lang::Ruby {
            if let Some(owner) = class.or(Some(id).filter(|_| decl.kind == "class")) {
                let owner = self.graph.decl(owner);
                let run = loose(&text[owner.span.0 as usize..owner.span.1 as usize]);
                if decl.kind == "class" && run.iter().any(|l| l.contains(&format!("{}.", decl.name))) {
                    return Some("it calls itself when its file is read".into());
                }
                if let Some(mixin) = class.and_then(|owner| self.takes_in(id, owner)) {
                    return Some(format!("its class takes in {mixin}, which may call it"));
                }
            }
        }
        let class = class?;
        // `[ModelProvider] class Rows`, where `ModelProviderAttribute` is written here: what looks for the mark calls what it finds.
        if matches!(lang, Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Php) && decl.public {
            let mark = self.graph.decl(class).root.as_deref().and_then(|r| r.strip_prefix("marked `")).map(|m| m.trim_end_matches('`').rsplit(['.', '\\']).next().unwrap_or(""));
            let ours = |m: &&str| [(*m).to_owned(), format!("{m}Attribute")].iter().any(|n| self.graph.named(n).any(|d| matches!(self.graph.decl(d).kind, "class" | "type")));
            if let Some(mark) = mark.filter(ours) {
                return Some(format!("its class is marked `{mark}`, for others to find what it holds"));
            }
        }
        if lang == Lang::Python && decl.public && self.graph.decl(class).name.ends_with("Mixin") {
            return Some("a class made to be taken by others, which may call it".into());
        }
        if let Some(base) = self.graph.mixed_with(class).filter(|_| !(lang.family() == Lang::Java && self.graph.closed(id))) {
            return Some(format!("another class takes it together with {base}, which may call it"));
        }
        let owner = self.graph.decl(class);
        let line = text.lines().nth(owner.line as usize - 1).unwrap_or("");
        if decl.public && line.split_whitespace().any(|w| w == "abstract") && self.graph.outside.told.contains_key(&owner.name) {
            return Some("offered to the classes that extend an abstract one".into());
        }
        let base = self.follows(id, class)?;
        Some(format!("its class follows {base}, which may call it"))
    }

    /// Sorts the answers on code between those that pass and those held back,
    /// then says each chain of dead code once, under its top.
    pub fn sort(&self, found: &mut Vec<Finding>) {
        let chained = |f: &Finding| matches!(f.group, "unused" | "test_only") && f.id.or(f.file).is_some() && f.used_by.is_some();
        // What tells against each, and whether it would if only tests had to be left out: each apart from the others.
        let told = sci_engine::parallel(found, |finding| {
            let held = match (finding.group, finding.id, finding.file) {
                _ if chained(finding) => None,
                ("unused" | "test_only", _, _) if finding.id.or(finding.file).is_some() => self.held(finding, &Gone::default(), finding.tested),
                ("local_export", Some(id), _) => {
                    let own = self.text_of.get(&self.graph.decls[id].0).copied().unwrap_or(usize::MAX);
                    let mention = self.mentioned(id, &Gone::default(), (own, 0, u32::MAX), false);
                    let held = match mention {
                        Some(Mention::Place(at)) => Some(format!("{} names it", self.place(at))),
                        _ => None,
                    };
                    held.or_else(|| self.walked(id)).or_else(|| kept::of_kit(&self.kits, &self.graph.file(id).path).then(|| KIT.into())).or_else(|| self.given(id).then(|| GIVEN.into())).or_else(|| self.sketch(id).then(|| "it stands in the documentation".to_owned())).or_else(|| matches!(mention, Some(Mention::Elsewhere)).then(|| ELSEWHERE.to_owned()))
                }
                _ => None,
            };
            let tests = held.is_some() && finding.group == "unused" && finding.id.is_some() && self.held(finding, &Gone::default(), true).is_none();
            (held, tests)
        });
        for (finding, (held, tests)) in found.iter_mut().zip(told) {
            if chained(finding) {
                (finding.group, finding.safe) = ("chain", false);
            }
            // Only tests name it: it is of their group, if nothing else speaks for it.
            if tests {
                (finding.group, finding.safe, finding.tested) = ("test_only", false, true);
                finding.check.insert(0, held.unwrap_or_default());
                continue;
            }
            if let Some(why) = held {
                (finding.group, finding.safe) = ("doubtful", false);
                finding.check.insert(0, why);
            }
        }
        // A parent that is not here may call it: not only tests reach it.
        for finding in found.iter_mut().filter(|f| f.why.starts_with("only tests")) {
            if let Some(id) = finding.id {
                if let Some(why) = self.parent_why(id) {
                    (finding.why, finding.group, finding.safe) = (why, "doubtful", false);
                }
            }
        }
        self.gather(found);
        self.chain_doubtful(found);
        for finding in found.iter_mut() {
            if let Some(why) = self.outside(finding).filter(|why| !finding.check.iter().any(|c| c == why)) {
                finding.safe = false;
                // Among the first three: no more are shown.
                finding.check.insert(finding.check.len().min(2), why.into());
            }
        }
        for finding in found.iter_mut().filter(|f| matches!(f.group, "unused" | "local_export" | "test_only")) {
            finding.offers = finding.id.map(|id| self.offers(id)).unwrap_or_default();
        }
        // `module.exports = { _internal, … }`: what can go is the entry, not a word `export` that is not there.
        for finding in found.iter_mut().filter(|f| f.group == "local_export") {
            let in_exports = finding.offers.iter().any(|(path, from, to)| {
                let Some(t) = self.texts.iter().position(|t| &t.path == path) else { return false };
                let Some(list) = self.lists.get(&t).and_then(|lists| lists.iter().find(|l| l.0 <= *from as usize && *to as usize <= l.1)) else { return false };
                let before = self.texts[t].text[..list.0].trim_end();
                before.strip_suffix('=').is_some_and(|b| b.trim_end().ends_with("module.exports"))
            });
            if in_exports {
                finding.why = format!("only its entry in `module.exports` can go: its file uses it, and no other of the {} file{} does", self.texts.len(), if self.texts.len() == 1 { "" } else { "s" });
            }
        }
        let code = |f: &Finding| f.id.is_some_and(|id| matches!(self.graph.decl(id).kind, "function" | "class"));
        by_file(found, code);
        for finding in found.iter_mut().filter(|f| f.why.starts_with("nothing in ") && !f.why.starts_with("nothing in its")) {
            if let Some(why) = finding.id.and_then(|id| self.elsewhere(id)) {
                finding.why = why;
            }
        }
        for finding in found.iter_mut().filter(|f| f.id.or(f.file).is_some()) {
            if finding.group == "unused" && finding.total < WORTH || finding.group == "local_export" && !code(finding) {
                // Not in the plain list, which is what is told safe and taken out.
                (finding.group, finding.safe) = ("small", false);
            }
        }
    }

    /// Its exact name, alone in a text, in code or in a setting of the project:
    /// `getDeclaredMethod("greet", …)`, `getattr(obj, "greet")` and their kin may call it.
    /// One rule for every language; it only ever makes the answer doubtful.
    fn in_string(&self, id: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        if !matches!(decl.kind, "function" | "class") {
            return None;
        }
        let own = self.text_of.get(&self.graph.decls[id].0).copied();
        let whole = self.graph.inner_class(id);
        for name in string_names(self.graph, id).into_iter().filter(|n| !whole || n.contains(['.', ':'])) {
            if let Some(spots) = self.strings.get(&name) {
                for (t, at) in spots {
                    let inside = own == Some(*t) && (decl.span.0 as usize..decl.span.1 as usize).contains(at);
                    // A list that offers names again is the gate's own business (`__all__`, `export {…}`): trim takes its items out.
                    let offered = self.lists.get(t).is_some_and(|l| l.iter().any(|(from, to)| *from <= *at && *at < *to));
                    if !inside && !offered {
                        return Some(format!("look: {} writes its name in a string", self.place((*t, *at))));
                    }
                }
            }
        }
        None
    }

    /// What tells against this answer, once all of `gone` is removed.
    fn held(&self, finding: &Finding, gone: &Gone, tested: bool) -> Option<String> {
        match (finding.id, finding.file) {
            (Some(id), _) if tested && self.for_tests(id) => Some("it says that it is there for the tests".into()),
            (Some(id), _) => {
                let mention = self.mentioned(id, gone, (usize::MAX, 0, 0), tested);
                self.gone_through(finding).or_else(|| match mention {
                    Some(Mention::Place(at)) => Some(format!("{} names it", self.place(at))),
                    _ => None,
                }).or_else(|| self.member_named(id, gone, tested)).or_else(|| self.in_string(id)).or_else(|| self.macro_made(id)).or_else(|| self.doubted(id)).or_else(|| matches!(mention, Some(Mention::Elsewhere)).then(|| ELSEWHERE.to_owned()))
            }
            (None, Some(file)) => self.whole(file, gone, tested),
            _ => None,
        }
    }

    /// A test that takes its whole file, to look at each thing it offers.
    fn gone_through(&self, finding: &Finding) -> Option<String> {
        let taken = finding.check.iter().filter_map(|c| c.strip_suffix(" takes all of its file"));
        let place = taken.filter_map(|t| self.walks.offered(t.split(':').next().unwrap_or(t))).next()?;
        Some(format!("{place} goes through all that its file offers"))
    }

    fn page(&self, t: usize) -> Arc<Page<'a>> {
        if let Some(page) = known(&self.pages).get(&t) {
            return page.clone();
        }
        let text: &'a str = &self.texts[t].text;
        let page = Arc::new(Page {
            lines: text.lines().collect(),
            unnamed: ["namespace {", "namespace\n{", "namespace\r\n{"].iter().filter_map(|n| Some(text.find(n)? + n.len())).min().unwrap_or(usize::MAX),
            brought: self.brought_whole(text),
        });
        known(&self.pages).entry(t).or_insert(page).clone()
    }

    /// `struct Adapter { Adapter() { handlers.push_back(init); } } adapter;`: the object is there for its constructor.
    fn ctor_why(&self, id: Id, text: &str, own: usize) -> Option<String> {
        let decl = self.graph.decl(id);
        let span = text.get(decl.span.0 as usize..decl.span.1 as usize)?;
        let words: Vec<&str> = crate::text::words(span).map(|(_, w)| w).collect();
        let at = words.iter().position(|w| *w == decl.name)?;
        let ty = words[..at].iter().rposition(|w| matches!(*w, "struct" | "class")).and_then(|i| words.get(i + 1)).or_else(|| words[..at].last()).copied()?;
        let ty = ty.split('<').next().unwrap_or(ty).rsplit("::").next().unwrap_or(ty);
        if ty.is_empty() || ty == decl.name {
            return None;
        }
        for ctor in self.graph.named(ty).filter(|c| {
            let d = self.graph.decl(*c);
            d.kind == "function" && d.name == ty && d.member && !d.promise && self.graph.above(*c).is_some_and(|a| self.graph.decl(a).name == ty)
        }) {
            let d = self.graph.decl(ctor);
            let Some(t) = self.text_of.get(&self.graph.decls[ctor].0).copied() else { continue };
            let body = self.texts[t].text.get(d.span.0 as usize..d.span.1 as usize).unwrap_or("");
            let inner = body.split_once('{').and_then(|(_, rest)| rest.rsplit_once('}')).map_or("", |(inner, _)| inner);
            let inner: String = inner.chars().filter(|c| !c.is_whitespace() && *c != ';').collect();
            if inner.is_empty() || !(inner.contains('(') || inner.contains('=') || inner.contains("++") || inner.contains("--")) {
                continue;
            }
            return Some(format!("its constructor runs work when the program starts ({})", self.place((t, d.span.0 as usize))));
        }
        // A type that is not here may still do work when it is made. Plain numbers and words are not that.
        let plain = matches!(ty, "int" | "long" | "short" | "char" | "bool" | "float" | "double" | "unsigned" | "signed" | "size_t" | "ssize_t" | "ptrdiff_t" | "auto" | "void");
        if !plain && !self.graph.named(ty).any(|o| matches!(self.graph.decl(o).kind, "class" | "type")) {
            return Some(format!("its constructor runs work when the program starts ({})", self.place((own, decl.span.0 as usize))));
        }
        None
    }

    /// A macro of C may put this name together out of pieces.
    fn macro_made(&self, id: Id) -> Option<String> {
        let decl = self.graph.decl(id);
        if !matches!(self.graph.file(id).lang, Some(Lang::C | Lang::Cpp)) {
            return None;
        }
        if let Some((_, _, path, line)) = self.pastes.iter().find(|(before, fixed, _, _)| decl.name.len() > fixed.len() && if *before { decl.name.starts_with(fixed.as_str()) } else { decl.name.ends_with(fixed.as_str()) }) {
            return Some(format!("may be put together by a macro: {path}:{line}"));
        }
        self.pasted.contains(&decl.name).then(|| "may be put together by a macro".to_owned())
    }

    fn doubted(&self, id: Id) -> Option<String> {
        if let Some(said) = known(&self.doubts).get(&id) {
            return said.clone();
        }
        let said = self.as_property(id).or_else(|| self.doubt(id));
        known(&self.doubts).insert(id, said.clone());
        said
    }

    fn span(&self, finding: &Finding) -> Option<Span> {
        match (finding.id, finding.file) {
            (Some(id), _) => Some((*self.text_of.get(&self.graph.decls[id].0)?, self.graph.decl(id).span.0, self.graph.decl(id).span.1)),
            (None, Some(file)) => Some((*self.text_of.get(&file)?, 0, u32::MAX)),
            _ => None,
        }
    }

    fn gather(&self, found: &mut Vec<Finding>) {
        // What each answer would count on its own, and who stands over each
        // declaration: what falls is said only of what nothing else calls
        // once the answers listed as safe are gone.
        let own: Vec<u32> = found.iter().map(|f| f.total).collect();
        let listed: Vec<bool> = found.iter().enumerate().map(|(i, f)| f.group == "unused" && f.safe && own[i] >= WORTH).collect();
        let mut parents: HashMap<Id, Vec<usize>> = HashMap::new();
        for (i, finding) in found.iter().enumerate() {
            for child in &finding.children {
                parents.entry(*child).or_default().push(i);
            }
        }
        let at: HashMap<String, usize> = found.iter().enumerate().filter(|(_, f)| f.group != "chain" || f.used_by.is_some()).map(|(i, f)| (format!("{}:{} {}", f.path, f.line, f.name), i)).collect();
        let mut below = Below::default();
        for (i, finding) in found.iter().enumerate().filter(|(_, f)| f.group == "chain") {
            if let Some(id) = finding.id {
                below.of_decl.insert(id, i);
            }
            for loader in &finding.loaders {
                below.of_file.entry(*loader).or_default().push(i);
            }
        }
        let mut taken = vec![false; found.len()];
        let top = |f: &Finding| matches!(f.group, "unused" | "test_only") && f.id.or(f.file).is_some();
        let mut gone = Gone::of(found.iter().filter(|f| top(f)).filter_map(|f| self.span(f)));
        let maybe: Vec<bool> = found.iter().map(|f| self.outside(f) == Some(MAYBE)).collect();
        // Those that code outside may use come first: what falls with them is not safe either.
        let (mut tops, rest): (Vec<usize>, Vec<usize>) = (0..found.len()).filter(|i| top(&found[*i])).partition(|i| maybe[*i]);
        tops.extend(rest);
        // What such a one leaves without a user is told apart when it may have others outside.
        let apart = |found: &mut Vec<Finding>, taken: &mut Vec<bool>, gone: &mut Gone, list: Vec<usize>| {
            for i in list {
                if found[i].group == "chain" && !taken[i] {
                    // Its user goes first.
                    (found[i].group, found[i].risky) = ("unused", true);
                    gone.extend(self.span(&found[i]));
                    let (falls, _, stays) = self.falls(i, found, &below, taken, &maybe, gone, &parents, &listed, &at);
                    self.under(i, &falls, found, taken);
                    stays_on(i, &stays, found);
                }
            }
        };
        for top in tops {
            let (falls, open, stays) = self.falls(top, found, &below, &taken, &maybe, &mut gone, &parents, &listed, &at);
            self.under(top, &falls, found, &mut taken);
            stays_on(top, &stays, found);
            apart(found, &mut taken, &mut gone, open);
        }
        // Functions that call each other and that nothing else calls have no top: the longest stands for them.
        let mut rings: Vec<usize> = (0..found.len()).filter(|i| found[*i].group == "chain" && found[*i].id.is_some() && !found[*i].tested).collect();
        rings.sort_by_key(|i| std::cmp::Reverse(found[*i].lines));
        for ring in rings {
            if taken[ring] || found[ring].group != "chain" {
                continue;
            }
            // Called by one that is not listed: it waits for that one, it does not stand for a ring.
            if found[ring].id.and_then(|id| parents.get(&id)).into_iter().flatten().any(|&p| found[p].group != "chain" && !listed[p]) {
                continue;
            }
            let before = gone.order.len();
            gone.extend(self.span(&found[ring]));
            taken[ring] = true;
            let (falls, open, stays) = self.falls(ring, found, &below, &taken, &maybe, &mut gone, &parents, &listed, &at);
            taken[ring] = false;
            if self.held(&found[ring], &gone, found[ring].tested).is_none() {
                self.under(ring, &falls, found, &mut taken);
                stays_on(ring, &stays, found);
                let own = Gone::of(falls.iter().chain([&ring]).filter_map(|i| self.span(&found[*i])));
                if let Some(other) = self.held(&found[ring], &own, found[ring].tested) {
                    found[ring].check.insert(0, format!("{other}: dead too, in an answer of its own, to remove first"));
                    found[ring].risky = true;
                }
                let top = &mut found[ring];
                (top.group, top.used_by) = ("unused", None);
                top.why = RING.into();
                apart(found, &mut taken, &mut gone, open);
            } else {
                gone.back_to(before);
            }
        }
        // What stays is called by what stays: say that caller, not one that goes.
        for i in 0..found.len() {
            if found[i].group != "chain" || taken[i] {
                continue;
            }
            let Some(id) = found[i].id else { continue };
            let Some(callers) = parents.get(&id) else { continue };
            let mut staying: Vec<usize> = Vec::new();
            for &p in callers {
                let over = root_of(found, &at, p);
                if !taken[over] && !listed[over] && !staying.contains(&p) {
                    staying.push(p);
                }
            }
            let goes = found[i].used_by.as_ref().and_then(|u| at.get(u)).is_some_and(|&n| {
                let over = root_of(found, &at, n);
                taken[over] || listed[over]
            });
            if goes {
                if let Some(&p) = staying.first() {
                    let more = staying.len() - 1;
                    found[i].used_by = Some(format!("{}:{} {}", found[p].path, found[p].line, found[p].name));
                    found[i].why = format!("only called by {}{}, which nothing names", found[p].name, if more > 0 { format!(" and {more} more") } else { String::new() });
                }
            }
        }
        // Dead code and tests name it: once the first is gone, tests alone do.
        let tested: HashSet<String> = found.iter().filter(|f| f.tested).map(|f| format!("{}:{} {}", f.path, f.line, f.name)).collect();
        for (_, finding) in found.iter_mut().enumerate().filter(|(i, f)| f.group == "chain" && f.tested && !taken[*i] && f.used_by.as_ref().is_none_or(|u| !tested.contains(u))) {
            finding.group = "test_only";
            if let Some(by) = finding.used_by.take() {
                finding.check.push(format!("{DEAD_TOO}{by}"));
            }
        }
        // Without a top that can be told, it stays what tests alone reach.
        let mut taken = taken.into_iter();
        found.retain(|_| !taken.next().unwrap_or(false));
    }

    /// The answers that have no other user than this one and what falls with it; apart, those
    /// that code outside may use, when it could not use this one. What would not
    /// itself be safe to remove stays, and is not counted with it.
    fn falls(&self, top: usize, found: &[Finding], below: &Below, taken: &[bool], maybe: &[bool], gone: &mut Gone, parents: &HashMap<Id, Vec<usize>>, listed: &[bool], at: &HashMap<String, usize>) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
        let next = |i: usize| {
            let files = found[i].file.and_then(|f| below.of_file.get(&f)).into_iter().flatten().copied();
            found[i].children.iter().filter_map(|c| below.of_decl.get(c).copied()).chain(files).collect::<Vec<_>>()
        };
        let mut waiting = next(top);
        let (mut out, mut open, mut stays) = (Vec::new(), Vec::new(), Vec::new());
        while let Some(n) = waiting.iter().position(|i| taken[*i] || out.contains(i) || stays.contains(i) || self.held(&found[*i], gone, found[*i].tested).is_none()) {
            let i = waiting.remove(n);
            // Its tests would not run without it.
            if found[i].tested && !found[top].tested {
                continue;
            }
            if maybe[i] && !maybe[top] {
                open.push(i);
                continue;
            }
            // Only what would itself be safe goes with it: `--apply` takes
            // no more than the list counts.
            if !found[i].check.is_empty() || found[i].risky {
                stays.push(i);
                continue;
            }
            // Still called once the listed ones are gone, it stays: another
            // answer over it that is not listed, or this top itself unlisted
            // with another answer still over it.
            let blocked = found[i].id.is_some_and(|id| parents.get(&id).into_iter().flatten().any(|&p| {
                if p == top || taken[p] || out.contains(&p) {
                    return false;
                }
                let over = root_of(found, at, p);
                !(over == top || taken[over] || out.contains(&over)) && (!listed[over] || !listed[top])
            }));
            if blocked {
                stays.push(i);
                continue;
            }
            if !taken[i] && !out.contains(&i) {
                gone.extend(self.span(&found[i]));
                waiting.extend(next(i));
                out.push(i);
            }
        }
        (out, open, stays)
    }

    fn under(&self, top: usize, falls: &[usize], found: &mut [Finding], taken: &mut [bool]) {
        found[top].others += falls.len();
        found[top].total += falls.iter().map(|i| found[*i].total).sum::<u32>();
        for i in falls {
            taken[*i] = true;
            let place = format!("{}:{} {}", found[*i].path, found[*i].line, found[*i].name);
            found[top].falls_with.push(place);
        }
    }

    /// A class is dead only when what it holds is.
    fn member_named(&self, class: Id, gone: &Gone, tested: bool) -> Option<String> {
        if self.graph.decl(class).kind != "class" {
            return None;
        }
        let span = self.graph.decl(class).span;
        let own = *self.text_of.get(&self.graph.decls[class].0)?;
        let members: Vec<Id> = self.graph.held(self.graph.decls[class].0).filter(|id| self.graph.above(*id) == Some(class) && self.graph.decl(*id).root.is_none() && text::compound(&self.graph.decl(*id).name)).collect();
        let inside = |m: Id| match self.mentioned(m, gone, (own, span.0, span.1), tested) {
            Some(Mention::Place(at)) => Some(at),
            _ => None,
        };
        if let Some(said) = members.iter().find_map(|m| inside(*m).map(|at| format!("{} names {}, which it holds", self.place(at), self.graph.decl(*m).name))) {
            return Some(said);
        }
        // A method it holds folds into this answer: its handler word in a
        // setting makes the class itself doubtful, not only the method.
        members.iter().find_map(|m| {
            let decl = self.graph.decl(*m);
            if decl.kind != "function" || !decl.member {
                return None;
            }
            let word = frames::handler_word(&decl.name)?;
            self.mentions.get(word)?.iter().find(|(t, _)| self.texts[*t].what != What::Code).map(|at| format!("{} names `{word}`: a framework may call {} for that name", self.place(*at), decl.path))
        })
    }

    /// `"dist/pristine-globals.js"`: a name of a file that is not one word.
    fn spelled_out(&self, stem: &str) -> Vec<(usize, usize)> {
        if stem.chars().all(text::is_word) {
            return Vec::new();
        }
        let joined = |c: char| text::is_word(c) || c == '-';
        let mut out = Vec::new();
        for (t, text) in self.texts.iter().enumerate().filter(|(_, t)| matches!(t.what, What::Code | What::Uses)) {
            let whole = |at: &usize| !text.text[..*at].ends_with(joined) && !text.text[at + stem.len()..].starts_with(joined);
            out.extend(text.text.match_indices(stem).map(|m| m.0).filter(whole).map(|at| (t, at)));
        }
        out
    }

    /// A file that no file loads: is it sure that nothing opens it?
    fn whole(&self, file: usize, gone: &Gone, tested: bool) -> Option<String> {
        let facts = &self.graph.files[file];
        let own = self.text_of.get(&file)?;
        if kept::of_kit(&self.kits, &facts.path) {
            return Some(KIT.into());
        }
        if self.graph.held(file).any(|id| self.sketch(id)) {
            return Some("it stands in the documentation".into());
        }
        if self.graph.held(file).any(|id| self.graph.decl(id).parent == NONE && self.given(id)) {
            return Some(GIVEN.into());
        }
        let left = |m: &&(usize, usize)| m.0 != *own && !(tested && self.in_test(m.0, m.1)) && !gone.holds(m.0, m.1);
        let spots = self.spelled_out(called(&facts.path));
        if let Some(m) = self.mentions.get(called(&facts.path)).into_iter().flatten().chain(&spots).find(left) {
            return Some(format!("{} has its name", self.place(*m)));
        }
        if text::stem(&facts.path).len() < 3 {
            return Some("its name is too short to be looked for".into());
        }
        let folder = text::folder(&facts.path);
        if self.busy.get(folder).copied().unwrap_or(0) == usize::from(self.loaded[file]) {
            return Some("no file of its folder is loaded by another: a tool or a host may open them by place".into());
        }
        let public = self.graph.held(file).filter(|id| self.graph.decl(*id).parent == NONE && self.graph.decl(*id).public && self.graph.decl(*id).name != "default");
        public.into_iter().find_map(|id| {
            let decl = self.graph.decl(id);
            let all = self.mentions.get(plain(&decl.name))?;
            // A declaration of this name in another file, and a use
            // that leads to it, name nothing here: only a use counts.
            let declared = self.declared(&decl.name, all, false);
            all.iter().find(|m| left(m) && !declared.contains(*m) && !self.bound(id, m.0, m.1)).map(|m| format!("{} names {}", self.place(*m), decl.name))
        })
    }
}

/// The top answer over this one, walking what names it; a ring stands for itself.
fn root_of(found: &[Finding], at: &HashMap<String, usize>, mut i: usize) -> usize {
    let mut seen = HashSet::new();
    loop {
        if found[i].group != "chain" || !seen.insert(i) {
            return i;
        }
        match found[i].used_by.as_ref().and_then(|u| at.get(u)) {
            Some(&n) if n != i => i = n,
            _ => return i,
        }
    }
}

/// Say, on the top answer, what does not fall with it and stays.
fn stays_on(top: usize, stays: &[usize], found: &mut [Finding]) {
    for i in stays {
        let said = format!("{} stays: look first", found[*i].name);
        if !found[top].check.contains(&said) {
            found[top].check.insert(0, said);
        }
    }
}

/// Functions of a file of C that others may call, and that nobody here does.
fn layer(graph: &Graph<'_>, file: usize, alive: &[bool]) -> Option<(usize, usize)> {
    if !matches!(graph.files[file].lang, Some(Lang::C | Lang::Cpp)) || graph.files[file].test {
        return None;
    }
    let open = |id: &Id| {
        let decl = graph.decl(*id);
        decl.kind == "function" && !decl.member && !decl.promise && decl.reach == Reach::Project && decl.name != "main"
    };
    let all: Vec<Id> = graph.held(file).filter(open).collect();
    let idle = all.iter().filter(|id| !alive[**id]).count();
    (idle >= 3 && idle * 5 >= all.len() * 2).then_some((idle, all.len()))
}

fn maker<'t>(text: &'t str, decl: &read::Decl) -> &'t str {
    frames::maker(text.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or(""))
}

/// Drizzle and SQLAlchemy read every table that is declared, named or not.
fn table(lang: Lang, text: &str, maker: &str) -> bool {
    let last = maker.rsplit('.').next().unwrap_or("");
    match lang {
        Lang::JavaScript | Lang::TypeScript => text.contains("drizzle-orm") && (["Table", "Enum", "View", "Schema", "Sequence"].iter().any(|e| last.ends_with(e)) || matches!(last, "relations" | "table" | "enum" | "view")),
        Lang::Python => last == "Table" && text.contains("sqlalchemy"),
        _ => false,
    }
}

/// The word by which a file is opened: that of its folder for an `index`.
fn called(path: &str) -> &str {
    let stem = text::stem(path);
    if matches!(stem, "index" | "__init__" | "mod") { text::folder(path).rsplit('/').next().unwrap_or(stem) } else { stem }
}

/// `struct _Page`: what is after the underscore.
fn underlined(decl: &read::Decl) -> Option<&str> {
    decl.name.strip_prefix('_').filter(|b| decl.kind == "class" && b.starts_with(char::is_uppercase))
}

/// A page whose language reads `item.limit` through `getLimit()`.
fn page(path: &str) -> bool {
    [".twig", ".html", ".latte", ".tpl", ".phtml", ".volt", ".blade.php"].iter().any(|e| path.ends_with(e))
}

/// Names that a file exports for nobody: one answer a file, functions first.
fn by_file(found: &mut Vec<Finding>, worth: impl Fn(&Finding) -> bool) {
    let mut first: HashMap<String, usize> = HashMap::new();
    let mut taken = vec![false; found.len()];
    let mut order: Vec<usize> = (0..found.len()).filter(|i| found[*i].group == "local_export").collect();
    order.sort_by_key(|i| (!worth(&found[*i]), *i));
    for i in order {
        let place = format!("{}:{} {}", found[i].path, found[i].line, found[i].name);
        match first.get(&found[i].path) {
            Some(top) => {
                found[*top].falls_with.push(place);
                let spans = found[i].spans.clone();
                found[*top].spans.extend(spans);
                let offers = found[i].offers.clone();
                found[*top].offers.extend(offers);
                taken[i] = true;
            }
            None => {
                first.insert(found[i].path.clone(), i);
            }
        }
    }
    let mut taken = taken.into_iter();
    found.retain(|_| !taken.next().unwrap_or(false));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_that_no_build_gives() {
        assert_eq!(left_out("//go:build ruleguard\n\npackage rules\n"), Some("ruleguard"));
        assert_eq!(left_out("//go:build linux\n\npackage a\n").or(left_out("//go:build !js\npackage a\n")).or(left_out("package a\n//go:build x\n")), None);
    }

    /// A whole text counts only where it can name code: a call argument, or a
    /// value in a table or a setting. Every other place only writes the word.
    #[test]
    fn a_name_in_a_string_counts_only_where_it_can_call() {
        use sci_uast::Lang;
        let counts = |text: &str, lang: Option<Lang>, name: &str| {
            let wanted: std::collections::HashSet<String> = std::collections::HashSet::from([name.to_owned()]);
            !quoted(text, lang, &[], &wanted).is_empty()
        };
        // Arguments of calls, in several languages.
        assert!(counts("Method m = Worker.class.getDeclaredMethod(\"greet\", String.class);", Some(Lang::Java), "greet"));
        assert!(counts("getattr(x, \"run\")", Some(Lang::Python), "run"));
        assert!(counts("assert mock('tried')", Some(Lang::Python), "tried"));
        assert!(counts("dispatch(\"ex.Worker.greet\")", Some(Lang::JavaScript), "ex.Worker.greet"));
        // Values in a table or a setting.
        assert!(counts("const o = {handler: \"greet\"};", Some(Lang::JavaScript), "greet"));
        assert!(counts("\"handler\": \"greet\"", None, "greet"));
        assert!(counts("HANDLERS = [\"greet\"]", Some(Lang::Python), "greet"));
        // An import or a load, by a path or by a bare name.
        assert!(!counts("import \"greet\";", Some(Lang::JavaScript), "greet"));
        assert!(!counts("require(\"greet\")", Some(Lang::JavaScript), "greet"));
        assert!(!counts("from './greet.js'", Some(Lang::JavaScript), "./greet.js"));
        assert!(!counts("from \"greet\" import x", Some(Lang::Python), "greet"));
        // A key of an object, a setting or a manifest.
        assert!(!counts("\"build\": \"node x.js\"", None, "build"));
        assert!(!counts("const o = {\"greet\": run};", Some(Lang::JavaScript), "greet"));
        assert!(!counts("\"greet\" => run", Some(Lang::Ruby), "greet"));
        // A name in a list of what a package offers.
        assert!(!counts("__all__ = [\"greet\", \"run\"]", Some(Lang::Python), "greet"));
        assert!(!counts("\"exports\": [\"greet\"]", None, "greet"));
        // A label of a test, a title and a log line.
        assert!(!counts("describe(\"greet\", () => {});", Some(Lang::JavaScript), "greet"));
        assert!(!counts("it(\"greet\", () => {});", Some(Lang::JavaScript), "greet"));
        assert!(!counts("test(\"greet\", () => {});", Some(Lang::JavaScript), "greet"));
        assert!(!counts("console.log(\"greet\");", Some(Lang::JavaScript), "greet"));
        assert!(!counts("print(\"greet\")", Some(Lang::Python), "greet"));
        assert!(!counts("System.out.println(\"greet\");", Some(Lang::Java), "greet"));
        assert!(!counts("println!(\"greet\");", Some(Lang::Rust), "greet"));
        assert!(!counts("t.Run(\"greet\", func(t *testing.T) {})", Some(Lang::Go), "greet"));
        assert!(!counts("title = \"greet\"", Some(Lang::Python), "greet"));
        assert!(!counts("const o = {title: \"greet\"};", Some(Lang::JavaScript), "greet"));
        // A text of its own, worked on as text.
        assert!(!counts("\"greet\".toUpperCase()", Some(Lang::JavaScript), "greet"));
    }
}
