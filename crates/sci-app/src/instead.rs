//! What to do instead of a copy, in steps that can be carried out: where the function has to stand, what to export, the
//! line that imports it. Told only "call it", two agents in three saw that loading its file would start a script, or run
//! the tests, and wrote the copy again.
use crate::loading::{self, Reach};
use sci_app::{App, Ready};
use sci_dup::is_test;
use sci_engine::pair::Text;
use sci_engine::reuse::Candidate;
use sci_fix::Project;
use std::cell::{LazyCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// Names of a file that is there to be shared.
const SHARED: [&str; 6] = ["shared", "common", "helpers", "utils", "util", "lib"];

/// The files read for one answer: one of six thousand lines is long to parse, and asked for by each of its functions.
#[derive(Default)]
pub struct Texts(RefCell<HashMap<String, Rc<Option<Text>>>>);

impl Texts {
    fn get(&self, app: &App, path: &str) -> Rc<Option<Text>> {
        self.0.borrow_mut().entry(path.to_owned()).or_insert_with(|| Rc::new(Text::open(app.engine().root(), path))).clone()
    }
}

/// A function that exists and is about to be written again.
pub struct Held {
    pub path: String,
    pub name: String,
    /// What holds it, when its name is that of what holds it and not of the function itself.
    pub holder: Option<String>,
    pub reach: Option<Reach>,
    pub lines: (u32, u32),
}

impl Held {
    pub fn new(app: &App, texts: &Texts, c: &Candidate) -> Self {
        let reach = (*texts.get(app, &c.path)).as_ref().and_then(|t| loading::reach(t, c.lines.0));
        Self { path: c.path.clone(), name: c.name.clone(), holder: c.holder.clone(), reach, lines: c.lines }
    }

    /// Whether nobody can call it from where it stands without an object of its class.
    pub fn held(&self) -> bool {
        self.holder.is_some() || matches!(self.reach, Some(Reach::Inside(_) | Reach::Object { .. }))
    }
}

/// The steps for the functions of one write, about to be written in `path`.
pub fn steps(app: &App, texts: &Texts, ready: &Ready, path: &str, text: &str, found: &[Held]) -> Vec<String> {
    let mut by_file: BTreeMap<&str, Vec<(&str, Reach)>> = BTreeMap::new();
    for held in found {
        if held.holder.is_some() {
            // No import calls it by the name of what holds it.
            continue;
        }
        let names = by_file.entry(&held.path).or_default();
        let name = held.name.rsplit(['.', ':']).next().unwrap_or(&held.name);
        if let Some(reach) = held.reach.clone().filter(|r| !names.iter().any(|n| n.0 == name && n.1 == *r)) {
            names.push((name, reach));
        }
    }
    by_file.into_iter().flat_map(|(at, names)| of_file(app, &texts.get(app, at), ready, (path, text), at, names, found)).collect()
}

fn of_file(app: &App, holder: &Option<Text>, ready: &Ready, (path, text): (&str, &str), at: &str, names: Vec<(&str, Reach)>, found: &[Held]) -> Vec<String> {
    let mut out = Vec::new();
    let Some(holder) = holder else { return out };
    // A component or page gives its script to nobody, exports of a module script apart.
    let whole = if holder.whole.is_empty() { &holder.source } else { &holder.whole };
    let inside = |n: &str| sci_langs::page::inside(at, whole, n);
    let cross = crossing(app, ready, at, &holder.source, path, text);
    let stays = |n: &str| format!("`{n}` stays inside its {}: move it to a module that both import.", if [".vue", ".svelte", ".astro"].iter().any(|e| at.ends_with(e)) { "component" } else { "page" });
    // In the file that exists, those that stand alone first, then those to lift out.
    let open = |r: &Reach| *r == Reach::Top;
    let lift = |r: &Reach| matches!(r, Reach::Inside(_) | Reach::Object { idle: true, .. });
    let all: Vec<&str> = names.iter().filter(|n| open(&n.1) && !inside(n.0)).chain(names.iter().filter(|n| lift(&n.1) && !inside(n.0))).map(|n| n.0).collect();
    let required = kind(at) == Some(Kind::Script) && sci_fix::common_js(holder);
    let why = if at == path || all.is_empty() { None } else { closed(holder, at) };
    let moved = why.is_some().then(|| {
        let (to, known) = shared(app, at, is_test(at));
        let old = if known { sci_engine::files::text(&app.engine().root().join(&to)).unwrap_or_default() } else { String::new() };
        // What stands there once it is moved.
        let new: String = all.iter().map(|n| match at.ends_with(".py") {
            true => format!("\ndef {n}():\n    pass\n"),
            false if required => format!("\nfunction {n}() {{}}\nmodule.exports.{n} = {n}\n"),
            false => format!("\nexport function {n}() {{}}\n"),
        }).collect();
        (to, known, old + &new)
    });
    // The project as it will be, made once and only if a line is asked for.
    let project = LazyCell::new(|| {
        let files: Vec<(&str, &str)> = std::iter::once((path, text)).chain(moved.iter().map(|m| (&*m.0, &*m.2))).collect();
        Project::over(app.engine(), &ready.state, &files)
    });
    let line = |from: &str, to: &str, names: &[&str]| {
        // Taken out of real files and asked again, 97 lines in 100 or more came back right in the others, 91 there.
        if from.ends_with(".kt") {
            return Err(String::new());
        }
        sci_fix::import_line(&project, from, to, names)
    };
    let mut lifted = Vec::new();
    for (name, reach) in names {
        let in_class = matches!(&reach, Reach::Class(class) if inside(class));
        if cross.is_some() && !inside(name) && !in_class && matches!(reach, Reach::Top | Reach::Class(_)) {
            out.push(sentence(name, cross.unwrap()));
            continue;
        }
        let module = found.iter().find(|h| h.path == at && h.name.rsplit(['.', ':']).next().unwrap_or(&h.name) == name).and_then(|h| app.away(path, at, name, h.lines, ""));
        match module {
            Some(sci_app::explain::Away::KeepNew { named }) => {
                out.push(format!("keep the new one and call it from {name} in {at}{}", if named { "; make it `public`" } else { "" }));
                continue;
            }
            Some(sci_app::explain::Away::Apart) => {
                out.push(format!("`{name}` in {at}: they are in modules that do not see each other: move it to one that both use."));
                continue;
            }
            Some(sci_app::explain::Away::Word("internal")) => {
                out.push(format!("`{name}` is internal in {at}: move it where both can call it, then keep that one."));
                continue;
            }
            _ => {}
        }
        match reach {
            Reach::Top if inside(name) => out.push(stays(name)),
            Reach::Top => {}
            Reach::Inside(outer) => {
                let outer = if outer.is_empty() { "another function".to_owned() } else { format!("`{outer}`") };
                out.push(format!("`{name}` is written inside {outer}: nothing else can call it. Lift it out of there, with a parameter for what it reads of {outer}."));
                if let Some(browser_old) = cross {
                    out.push(sentence(name, browser_old));
                }
                lifted.push(name);
            }
            Reach::Class(class) => {
                if inside(name) || inside(&class) {
                    out.push(stays(name));
                } else {
                    let import = if at == path { None } else { line(at, path, &[&class]).ok().flatten() };
                    let first = import.map_or(String::new(), |l| format!("`{l}`, then "));
                    out.push(format!("`{name}` belongs to the class `{class}`: in `{path}`, {first}`{class}{}{name}(…)`.", if at.ends_with(".php") || at.ends_with(".rs") { "::" } else { "." }));
                }
            }
            Reach::Object { class, idle: true } => {
                out.push(format!("`{name}` is a method of `{class}` and reads nothing of its object. Lift it out of the class."));
                if let Some(browser_old) = cross {
                    out.push(sentence(name, browser_old));
                }
                lifted.push(name);
            }
            Reach::Object { class, .. } => out.push(format!("`{name}` is a method of `{class}`: call it on a `{class}`. Where there is none, let both call one function that takes what it reads of its object as parameters.")),
        }
    }
    if cross.is_some() || at == path || all.is_empty() {
        return out;
    }
    let list = all.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    if let (Some(why), Some((to, known, _))) = (why, &moved) {
        let new = if *known { "" } else { " (a new file)" };
        let with = |user: &str| line(to, user, &all).ok().flatten().map_or(String::new(), |l| format!(" with `{l}`"));
        // Run by its path, such a file finds what is beside it, and nothing by the name of a package: only its own imports tell.
        let package = at.split('/').next().unwrap_or("");
        let says = |l: &str| ["from ", "import "].iter().any(|w| l.strip_prefix(w).is_some_and(|m| m.starts_with('.') || m.split(['.', ' ']).next() == Some(package)));
        let alone = why == UNNAMED && !holder.source.lines().any(says);
        let (one, two) = (if alone { String::new() } else { with(at) }, with(path));
        let both = if alone { format!("import them in `{path}`{two}, and in `{at}` by the way it is run") } else if one == two { format!("import them in `{at}` and in `{path}`{two}") } else { format!("import them in `{at}`{one} and in `{path}`{two}") };
        let export = if at.ends_with(".py") { "" } else if required { ", given by its `module.exports`" } else { ", exported" };
        out.push(format!("`{at}` {why}, so nothing can be imported from it. Move {list} from it to `{to}`{new}{export}, and {both}."));
        return out;
    }
    match line(at, path, &all) {
        Ok(Some(line)) => {
            let hidden: Vec<String> = all.iter().filter(|n| kind(at) == Some(Kind::Script) && (lifted.contains(n) || !exported(&holder.source, n))).map(|n| format!("`{n}`")).collect();
            let export = match hidden.is_empty() {
                true => String::new(),
                false if required => format!("add {} to the `module.exports` of `{at}`, then ", hidden.join(", ")),
                false => format!("export {} from `{at}`, then ", hidden.join(", ")),
            };
            out.push(format!("In `{path}`: {export}`{line}`."));
        }
        Ok(None) => out.push(format!("`{path}` is of the same package: call {list} there without an import.")),
        // The place is told, and no line that may fail.
        Err(_) => {}
    }
    out
}

/// Whether the two files run in different worlds: a browser script and a
/// Node module, in either order. `true` when the old one is the browser script.
fn crossing(app: &App, ready: &Ready, at: &str, old: &str, path: &str, new: &str) -> Option<bool> {
    if kind(at) != Some(Kind::Script) || kind(path) != Some(Kind::Script) {
        return None;
    }
    if browser(app, ready, at, old) && node(new) {
        return Some(true);
    }
    if node(old) && browser(app, ready, path, new) {
        return Some(false);
    }
    None
}

fn sentence(name: &str, browser_old: bool) -> String {
    if browser_old {
        format!("`{name}` lives in a browser script, and this file runs in Node: to share it, put it in a file both can load.")
    } else {
        format!("`{name}` lives in a Node module, and this file runs in a browser: to share it, put it in a file both can load.")
    }
}

/// Whether a script runs in Node: by `require`, `module.exports`, `process`
/// or a `node:` import.
fn node(source: &str) -> bool {
    source.contains("require(") || source.contains("module.exports") || source.contains("exports.") || source.contains("process.") || source.contains("node:")
}

/// Whether a script is written for a browser: an IIFE that hangs on a global,
/// a file with no module words that reads `window` or `document`, or one a
/// page loads without `type="module"`.
fn browser(app: &App, ready: &Ready, path: &str, source: &str) -> bool {
    browser_text(source) || loaded_by_page(app, ready, path)
}

fn browser_text(source: &str) -> bool {
    let word = |w: &str| source.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'))).any(|x| x == w);
    if (source.contains("(function") || source.contains("(()")) && (word("window") || word("globalThis") || word("self")) {
        return true;
    }
    let module = source.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("import ") || l.starts_with("import{") || l.starts_with("export ") || l.starts_with("export{")
    }) || source.contains("require(")
        || word("module");
    !module && (word("window") || word("document"))
}

fn loaded_by_page(app: &App, ready: &Ready, path: &str) -> bool {
    ready.state.files.iter().filter(|f| sci_langs::is_page(&f.path)).any(|f| {
        let Some(source) = sci_engine::files::text(&app.engine().root().join(&f.path)).ok() else { return false };
        script_src(&source, &f.path, path)
    })
}

/// Whether a page loads `target` with a `<script src>` that is not a module.
fn script_src(source: &str, page: &str, target: &str) -> bool {
    let mut at = 0;
    while let Some(i) = source[at..].find("<script") {
        at += i;
        let rest = &source[at..];
        if !rest.as_bytes().get(7).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/')) {
            at += 1;
            continue;
        }
        let end = rest.find('>').map_or(rest.len(), |j| j);
        let tag = &rest[..end];
        let value = |name: &str| -> Option<String> {
            let mut from = 0;
            while let Some(j) = tag[from..].find(name).map(|j| j + from) {
                let before = tag[..j].chars().next_back();
                let after = tag[j + name.len()..].trim_start();
                if before.is_none_or(|c| c.is_whitespace()) {
                    if let Some(v) = after.strip_prefix('=') {
                        let v = v.trim_start();
                        return Some(match v.chars().next() {
                            Some(q @ ('"' | '\'')) => v[q.len_utf8()..].split(q).next().unwrap_or("").to_owned(),
                            _ => v.split_whitespace().next().unwrap_or("").trim_end_matches(['>', '/']).to_owned(),
                        });
                    }
                }
                from = j + name.len();
            }
            None
        };
        if let Some(src) = value("src") {
            if value("type").as_deref() != Some("module") && same_file(page, &src, target) {
                return true;
            }
        }
        at += end + 1;
    }
    false
}

/// `src` of a page, resolved, against the file it would load.
fn same_file(page: &str, src: &str, target: &str) -> bool {
    let joined = match src.strip_prefix('/') {
        Some(stripped) => stripped.to_owned(),
        None => match page.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{src}"),
            None => src.to_owned(),
        },
    };
    let mut out: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/") == target.trim_start_matches('/')
}

const UNNAMED: &str = "has a name that Python cannot import";

/// Why nothing can be imported from a file, when that is so.
fn closed(holder: &Text, at: &str) -> Option<String> {
    let kind = kind(at)?;
    if let Some(line) = loading::starts(holder) {
        return Some(format!("starts its work when it is loaded (line {line})"));
    }
    if is_test(at) || loading::tests(holder) {
        return Some("runs its tests when it is loaded".to_owned());
    }
    let (folders, stem, _) = parts(at);
    let why = match kind {
        Kind::Python => (!stem.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(UNNAMED),
        // Next.js refuses to build a page that exports anything of its own.
        Kind::Script => (folders.contains(&"app") && ["page", "layout", "route"].contains(&stem)).then_some("is a page, which may export nothing else"),
    };
    why.map(str::to_owned)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Script,
    Python,
}

fn kind(path: &str) -> Option<Kind> {
    match path.rsplit_once('.')?.1 {
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts" | "cts" => Some(Kind::Script),
        "py" => Some(Kind::Python),
        _ => None,
    }
}

fn parts(path: &str) -> (Vec<&str>, &str, &str) {
    let mut folders: Vec<&str> = path.split('/').collect();
    let file = folders.pop().unwrap_or("");
    let (stem, end) = file.rsplit_once('.').unwrap_or((file, ""));
    (folders, stem, end)
}

/// A file beside `at` that both can load, and whether it is there.
fn shared(app: &App, at: &str, tests: bool) -> (String, bool) {
    let (folders, _, end) = parts(at);
    let place = |stem: &str| [folders.join("/"), format!("{stem}.{end}")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
    if tests {
        let to = place(if end == "py" { "helpers_for_tests" } else { "test-helpers" });
        let there = app.engine().root().join(&to).is_file();
        return (to, there);
    }
    let quiet = |p: &String| Text::open(app.engine().root(), p).is_some_and(|t| loading::starts(&t).is_none());
    SHARED.iter().map(|s| place(s)).find(quiet).map_or_else(|| (place("shared"), false), |p| (p, true))
}

/// Whether the text of a script gives `name` to others.
fn exported(source: &str, name: &str) -> bool {
    let word = |l: &str| l.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').any(|w| w == name);
    source.lines().any(|l| (l.starts_with("export ") || l.contains("exports")) && word(l.split(['(', '=']).next().unwrap_or(l)) || l.contains("module.exports") && word(l))
        || ["export {", "module.exports = {"].iter().any(|open| source.split(open).skip(1).any(|rest| word(rest.split('}').next().unwrap_or(""))))
}

#[cfg(test)]
mod tests {
    use super::{browser_text, exported, node, script_src};

    #[test]
    fn what_a_file_exports_is_read() {
        assert!(exported("export async function read(x) {}\n", "read") && exported("const read = 1;\nexport {\n  a,\n  read,\n};\n", "read"));
        assert!(exported("module.exports = { a, read };\n", "read") && exported("export const read = () => 1;\n", "read"));
        assert!(!exported("function read() {}\nexport function write() { read(); }\n", "read"));
    }

    #[test]
    fn browser_and_node_scripts_are_told_apart() {
        let iife = "(function () {\n  function parse(s) { return s; }\n  window.Widget = { parse };\n})();\n";
        assert!(browser_text(iife));
        assert!(browser_text("const el = document.getElementById('x');\nfunction parse(s) { return s; }\n"));
        assert!(!browser_text("export function parse(s) { return s + window.location; }\n"));
        assert!(!browser_text("module.exports = { parse };\nfunction parse(s) { return window.x ? s : s; }\n"));
        assert!(node("const fs = require('node:fs');\nmodule.exports = {};\n"));
        assert!(node("process.exit(0);\n"));
        assert!(!node(iife));
        // Loaded by a page, without `type="module"`.
        let page = "<html><body><script src=\"../public/js/widget.js\"></script></body></html>\n";
        assert!(script_src(page, "views/index.html", "public/js/widget.js"));
        let page = "<script type=\"module\" src=\"widget.js\"></script>\n";
        assert!(!script_src(page, "index.html", "widget.js"));
        assert!(!script_src(page, "index.html", "other.js"));
    }
}
