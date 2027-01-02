//! The imports of a file once its code changed: what it takes now joins the
//! list that is there, in its order, and what nothing reads any more leaves it.
use crate::layout::{list, said_in};
use crate::project::Project;
use crate::view::{line_end, line_start, slice};
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Role};
use std::collections::HashSet;

/// One name taken from a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    pub module: String,
    pub name: String,
    pub alias: Option<String>,
    /// `import type`: gone once compiled, so it can close no circle.
    pub typed: bool,
}

impl Take {
    /// As a language writes it: `a as b`.
    fn item(&self) -> String {
        match &self.alias {
            Some(alias) if *alias != self.name => format!("{} as {alias}", self.name),
            _ => self.name.clone(),
        }
    }
}

/// The source with these names imported.
pub fn take(project: &Project, text: &Text, takes: &[Take]) -> Option<String> {
    let mut source = text.source.clone();
    let width = project.width(text);
    for t in takes {
        let now = Text::read(&text.path, source)?;
        source = one(&now, t, width);
    }
    Some(source)
}

fn imports(text: &Text) -> Vec<NodeId> {
    text.tree.children(0).filter(|c| text.tree.node(*c).kind == Kind::Import).collect()
}

fn script(lang: Lang) -> bool {
    matches!(lang, Lang::JavaScript | Lang::TypeScript)
}

/// The items of the list of an import, as written, and where the list is.
fn items(text: &Text, import: NodeId) -> Option<(Vec<String>, usize, usize)> {
    let n = text.tree.node(import);
    let (start, end) = (n.start as usize, n.end as usize);
    let written = &text.source[start..end];
    let (from, to) = if script(text.tree.lang) {
        (written.find('{')? + 1, written.rfind('}')?)
    } else {
        let from = written.find(" import ")? + 8;
        match written[from..].find('(') {
            Some(i) => (from + i + 1, written.rfind(')')?),
            None => (from, written.len()),
        }
    };
    let inner = written.get(from..to)?;
    if inner.contains(['#', '*']) || inner.contains("//") {
        return None;
    }
    let all = inner.split(',').map(|i| i.trim().trim_end_matches('\\').trim().to_owned()).filter(|i| !i.is_empty()).collect();
    Some((all, start, end))
}

/// Constants, then classes, then the rest: as isort has them.
fn order(item: &str) -> (u8, String) {
    let name = item.split_whitespace().next().unwrap_or(item);
    let kind = if name.len() > 1 && !name.contains(char::is_lowercase) { 0 } else if name.starts_with(char::is_uppercase) { 1 } else { 2 };
    (kind, name.to_owned())
}

/// The statement again, with this list.
fn written(text: &Text, import: NodeId, items: &[String], width: usize) -> Option<String> {
    let whole = slice(text, import);
    let many = whole.contains('\n');
    if script(text.tree.lang) {
        let (open, close) = (whole.find('{')?, whole.rfind('}')?);
        let (head, tail) = (&whole[..open], &whole[close + 1..]);
        let gap = if whole[open + 1..].starts_with(' ') || many && spaced(text) { " " } else { "" };
        let line = format!("{head}{{{gap}{}{gap}}}{tail}", items.join(", "));
        if !many && (line.chars().count() <= width || whole.chars().count() > width) {
            return Some(line);
        }
        // It was folded for its length: on one line again, as its formatter would.
        let before = whole.split_whitespace().collect::<Vec<_>>().join(" ");
        if many && line.chars().count() <= width && before.trim_end().chars().count() > width {
            return Some(line);
        }
        let unit = whole.lines().nth(1).filter(|_| many).map_or("  ", |l| &l[..l.len() - l.trim_start().len()]);
        let last = if many && !whole[..close].trim_end().ends_with(',') { "" } else { "," };
        return Some(format!("{head}{{\n{unit}{}{last}\n}}{tail}", items.join(&format!(",\n{unit}"))));
    }
    let head = &whole[..whole.find(" import ")? + 8];
    let line = format!("{head}{}", items.join(", "));
    if !many && line.chars().count() <= width {
        return Some(line);
    }
    let unit = whole.lines().nth(1).filter(|_| many).map_or("    ", |l| &l[..l.len() - l.trim_start().len()]);
    // Several on a line, below each other or not: as they are.
    let beside = !whole[whole.find('(').map_or(0, |i| i + 1)..].starts_with(['\n', '\r']);
    if many && whole.contains('(') && (beside || whole.lines().skip(1).any(|l| l.trim_end_matches([',', ' ', ')']).contains(','))) {
        let fold = |items: &[String]| {
            let mut lines = vec![format!("{head}(")];
            lines.extend((!beside).then(|| unit.to_owned()));
            for (i, item) in items.iter().enumerate() {
                let last = i + 1 == items.len();
                let more = format!("{item}{}", if last { ")" } else { "," });
                let line = lines.last_mut()?;
                let empty = line.trim().is_empty() || line.ends_with('(');
                if !empty && line.chars().count() + 1 + more.chars().count() > width {
                    lines.push(format!("{unit}{more}"));
                } else {
                    *line = format!("{line}{}{more}", if empty { "" } else { " " });
                }
            }
            let all = lines.join("\n");
            let apart = whole.trim_end().trim_end_matches(')').ends_with('\n');
            Some(if apart { format!("{},\n)", all.trim_end_matches(')')) } else { all })
        };
        // Folded by hand: only what is new is written.
        let old = self::items(text, import).map_or(Vec::new(), |i| i.0);
        let new = items.iter().position(|i| !old.contains(i)).filter(|_| items.len() == old.len() + 1);
        if let Some(at) = new.filter(|at| *at > 0 && fold(&old).as_deref() != Some(whole)) {
            let before = &items[at - 1];
            let part = |c: char| c.is_alphanumeric() || c == '_';
            let end = whole.match_indices(before.as_str()).map(|(i, m)| i + m.len()).find(|e| *e > head.len() && !whole[*e..].starts_with(part) && !whole[..*e - before.len()].ends_with(part))?;
            let line = whole[..end].rsplit('\n').next()?.chars().count() + whole[end..].lines().next().map_or(0, |l| l.chars().count());
            let gap = if line + 2 + items[at].chars().count() > width { format!(",\n{unit}") } else { ", ".into() };
            return Some(format!("{}{gap}{}{}", &whole[..end], items[at], &whole[end..]));
        }
        return fold(items);
    }
    Some(format!("{head}(\n{unit}{},\n)", items.join(&format!(",\n{unit}"))))
}

/// Does the file write `{ a }`, not `{a}`?
fn spaced(text: &Text) -> bool {
    let (with, without) = (text.source.matches("{ ").count(), text.source.lines().filter(|l| l.starts_with("import {") && !l.starts_with("import { ")).count());
    let named = text.source.lines().any(|l| l.starts_with("import { "));
    let tight = text.source.match_indices('{').any(|(at, _)| text.source[at + 1..].starts_with(char::is_alphanumeric) && !text.source[..at].ends_with('$'));
    named || without == 0 && (with > 0 || !tight)
}

/// A module under one name: `import sys`, `import * as fs from 'fs'`.
fn entire(text: &Text, all: &[NodeId], t: &Take) -> String {
    let name = t.alias.as_deref().unwrap_or(&t.module);
    let line = if script(text.tree.lang) {
        let (quote, end) = signs(text, all);
        format!("import {}* as {name} from {quote}{}{quote}{end}\n", if t.typed { "type " } else { "" }, t.module)
    } else if t.module.split('.').next() == Some(name) || t.alias.is_none() {
        format!("import {}\n", t.module)
    } else {
        format!("import {} as {name}\n", t.module)
    };
    let (at, before, after) = spot(text, all, &t.module);
    format!("{}{before}{line}{after}{}", &text.source[..at], &text.source[at..])
}

/// The quote and the end of the imports of a script.
fn signs(text: &Text, all: &[NodeId]) -> (char, &'static str) {
    let (tree, source) = (&text.tree, &text.source);
    let head = all.iter().map(|i| slice(text, *i));
    let double = head.clone().filter(|h| h.contains('"')).count() * 2 > head.count().max(1);
    let double = double || all.is_empty() && source.matches('"').count() > source.matches('\'').count();
    let end = match all.last() {
        Some(last) if source[tree.node(*last).end as usize..].starts_with(';') || slice(text, *last).ends_with(';') => ";",
        Some(_) => "",
        None => crate::call::ending(text, ";"),
    };
    (if double { '"' } else { '\'' }, end)
}

/// A new import of a script, as the file writes its own.
pub fn line(text: &Text, module: &str, names: &str) -> String {
    written_new(text, &imports(text), module, names, false)
}

fn written_new(text: &Text, all: &[NodeId], module: &str, names: &str, typed: bool) -> String {
    let gap = if spaced(text) { " " } else { "" };
    let (quote, end) = signs(text, all);
    let word = if typed { "import type" } else { "import" };
    format!("{word} {{{gap}{names}{gap}}} from {quote}{module}{quote}{end}")
}

fn one(text: &Text, t: &Take, width: usize) -> String {
    let (tree, source) = (&text.tree, &text.source);
    let all = imports(text);
    if matches!(t.name.as_str(), "" | "*") {
        return entire(text, &all, t);
    }
    for id in all.iter().copied().filter(|i| tree.name(*i) == t.module) {
        let whole = slice(text, id);
        if whole.starts_with("import type ") != t.typed || whole.starts_with("export") {
            continue;
        }
        let Some((mut items, start, end)) = items(text, id) else {
            // A remark is among its names: only what is new is written.
            let at = tree.node(id).start as usize + whole.find('(').map_or(0, |i| i + 1);
            let line = source[line_start(source, at)..line_end(source, at)].trim_end().chars().count();
            if tree.lang == Lang::Python && whole.contains('(') && !whole.contains('*') && !source[at..].starts_with('\n') && line + t.item().chars().count() + 2 <= width {
                return format!("{}{}, {}", &source[..at], t.item(), &source[at..]);
            }
            continue;
        };
        let item = t.item();
        if items.contains(&item) {
            return source.clone();
        }
        let sorted = |i: &[String]| i.len() > 1 && i.windows(2).all(|w| if script(tree.lang) { w[0].to_lowercase() <= w[1].to_lowercase() } else { order(&w[0]) <= order(&w[1]) });
        let at = if tree.lang == Lang::Python && items.len() < 2 || sorted(&items) {
            items.iter().position(|i| if script(tree.lang) { i.to_lowercase() > item.to_lowercase() } else { order(i) > order(&item) })
        } else {
            None
        };
        items.insert(at.unwrap_or(items.len()), item);
        if let Some(new) = written(text, id, &items, width) {
            return format!("{}{new}{}", &source[..start], &source[end..]);
        }
    }
    // `util` is there with all that the module gives: `util.plural(…)`.
    let whole = |id: &NodeId| slice(text, *id).strip_prefix("import * as ").filter(|_| !t.typed)?.split_whitespace().next();
    if let Some(all) = all.iter().filter(|i| script(tree.lang) && t.alias.is_none() && tree.name(**i) == t.module).find_map(whole) {
        let part = |c: char| c.is_alphanumeric() || c == '_' || c == '$' || c == '.';
        let mut out = String::new();
        let mut last = 0;
        for (i, _) in source.match_indices(&format!("{}(", t.name)).filter(|(i, _)| !source[..*i].ends_with(part)) {
            out += &source[last..i];
            out += &format!("{all}.");
            last = i;
        }
        if last > 0 {
            return out + &source[last..];
        }
    }
    let line = if script(tree.lang) {
        written_new(text, &all, &t.module, &t.item(), t.typed) + "\n"
    } else {
        let head = format!("from {} import ", t.module);
        let line = list(tree.lang, width, "", "    ", &format!("{head}("), &[t.item()], ")");
        if line.contains('\n') { format!("{line}\n") } else { format!("{head}{}\n", t.item()) }
    };
    let (at, before, after) = spot(text, &all, &t.module);
    format!("{}{before}{line}{after}{}", &source[..at], &source[at..])
}

/// Where a new import goes, and the empty lines around it.
fn spot(text: &Text, all: &[NodeId], module: &str) -> (usize, &'static str, &'static str) {
    let (tree, source) = (&text.tree, &text.source);
    let end = |id: NodeId| line_end(source, tree.node(id).end as usize);
    let head: Vec<NodeId> = {
        // Those of the head: one may come after code.
        let mut out: Vec<NodeId> = Vec::new();
        for id in tree.children(0) {
            match tree.node(id).kind {
                Kind::Import => out.push(id),
                Kind::Literal => {}
                _ if out.is_empty() => {}
                _ => break,
            }
        }
        if out.is_empty() { all.to_vec() } else { out }
    };
    let Some(last) = head.last().copied() else {
        return empty(text);
    };
    if script(tree.lang) {
        return (end(last), "", "");
    }
    let first = |m: &str| m.split('.').next().unwrap_or("").to_owned();
    let own = first(module);
    // `sys.path.append(…)`: what is only found from there on comes after it.
    let after = |id: &NodeId| tree.node(*id).kind != Kind::Import && slice(text, *id).contains("sys.path");
    let opens = tree.children(0).filter(after).filter(|id| !tree.node(*id).kind.eq(&Kind::Function)).filter(|id| tree.node(*id).kind != Kind::Class).last();
    let head = match opens.filter(|_| !STANDARD.contains(&own.as_str()) && !head.iter().any(|i| first(tree.name(*i)) == own)) {
        Some(opens) => {
            let next: Vec<NodeId> = tree.children(0).skip_while(|id| *id != opens).skip(1).take_while(|id| tree.node(*id).kind == Kind::Import).collect();
            if next.is_empty() {
                return (end(opens), "", "");
            }
            next
        }
        None => head,
    };
    let from = |id: NodeId| slice(text, id).starts_with("from ");
    let group: Vec<NodeId> = head.iter().copied().filter(|i| first(tree.name(*i)) == own && from(*i)).collect();
    if let Some(next) = group.iter().find(|i| tree.name(**i) > module) {
        return (line_start(source, tree.node(*next).start as usize), "", "");
    }
    if let Some(at) = group.last() {
        return (end(*at), "", "");
    }
    // Beside the packages of the project, when the file has some.
    let near = |id: &NodeId| !source[line_start(source, tree.node(*id).start as usize)..].starts_with(char::is_whitespace);
    let known: Vec<NodeId> = head.iter().copied().filter(near).collect();
    let library = |id: NodeId| STANDARD.contains(&first(tree.name(id)).as_str());
    if STANDARD.contains(&own.as_str()) {
        let same: Vec<NodeId> = known.iter().copied().filter(|i| library(*i) && tree.name(*i) != "__future__").collect();
        if let Some(at) = same.last() {
            let next = same.iter().find(|i| from(**i) && tree.name(**i) > module);
            return next.map_or((end(*at), "", ""), |n| (line_start(source, tree.node(*n).start as usize), "", ""));
        }
        if let Some(first) = known.iter().find(|i| !library(**i)) {
            return (line_start(source, tree.node(*first).start as usize), "", "\n");
        }
    }
    match known.last().copied() {
        Some(id) if library(id) => (end(id), "\n", ""),
        Some(id) => {
            // The last group, in its order.
            let start = known.iter().rposition(|i| source[..tree.node(*i).start as usize].ends_with("\n\n")).unwrap_or(0);
            let next = known[start..].iter().find(|i| from(**i) && tree.name(**i) > module);
            next.map_or((end(id), "", ""), |n| (line_start(source, tree.node(*n).start as usize), "", ""))
        }
        None => (end(last), "", ""),
    }
}

/// A file without imports: below what it says of itself.
fn empty(text: &Text) -> (usize, &'static str, &'static str) {
    let (tree, source) = (&text.tree, &text.source);
    let mut at = 0;
    while source[at..].starts_with("#!") || source[at..].starts_with("'use ") || source[at..].starts_with("\"use ") {
        at = line_end(source, at);
    }
    if !script(tree.lang) {
        let doc = tree.children(0).next().filter(|c| tree.node(*c).kind == Kind::Literal);
        return match doc {
            Some(d) => (line_end(source, tree.node(d).end as usize), "\n", ""),
            None => (at, "", "\n\n"),
        };
    }
    // A comment that an empty line follows is about the file.
    let from = at;
    if source[at..].starts_with("/*") {
        at = source[at..].find("*/").map_or(at, |i| line_end(source, at + i));
    } else {
        while source[at..].starts_with("//") {
            at = line_end(source, at);
        }
    }
    let first = tree.children(0).map(|c| tree.node(c).start as usize).min().unwrap_or(source.len());
    // Written with `//` over several lines, it is not the one of the function below.
    let banner = source[from..].starts_with("//") && source[from..at].lines().count() > 1 && at <= first;
    if banner && !source[at..].starts_with('\n') {
        (at, "", "\n")
    } else if at > from && source[at..].starts_with('\n') {
        (at + 1, "", "\n")
    } else {
        (from, "", "\n")
    }
}

/// The source without the imports that `old` used and nothing uses here.
pub fn idle(old: &Text, new: &Text, width: usize) -> String {
    let source = &new.source;
    let (tree, lang) = (&new.tree, new.tree.lang);
    if !(lang == Lang::Python || script(lang)) || new.path.ends_with("__init__.py") {
        return source.clone();
    }
    // What the imports say is not a use.
    let words = |t: &Text| -> HashSet<String> {
        let mut rest = t.source.clone().into_bytes();
        let mut last = rest.len();
        for id in imports(t).into_iter().rev() {
            let n = t.tree.node(id);
            // `import a, b` is one statement for two imports.
            if !slice(t, id).starts_with("export") && n.end as usize <= last {
                rest[n.start as usize..n.end as usize].fill(b' ');
                last = n.start as usize;
            }
        }
        String::from_utf8(rest).map_or_else(|_| HashSet::new(), |rest| said_in(&t.tree, &rest).into_iter().map(str::to_owned).collect())
    };
    let (before, after) = (words(old), words(new));
    let mut out = source.clone();
    for id in imports(new).into_iter().rev() {
        let whole = slice(new, id);
        if whole.starts_with("export") || whole.contains("__future__") {
            continue;
        }
        let names: Vec<&str> = tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName)
            .map(|c| tree.child(c, Role::Target).map_or(tree.name(c), |t| tree.name(t))).collect();
        let gone = |n: &str| !n.is_empty() && before.contains(n) && !after.contains(n);
        let bare = |n: &str| n.split('.').next().unwrap_or(n).to_owned();
        let n = tree.node(id);
        let (start, end) = (line_start(source, n.start as usize), line_end(source, n.end as usize));
        let alone = imports(new).iter().filter(|o| (start..end).contains(&(tree.node(**o).start as usize))).count() == 1;
        let names: Vec<String> = if names.is_empty() && lang == Lang::Python { vec![bare(tree.name(id))] } else { names.into_iter().map(str::to_owned).collect() };
        if !alone || names.is_empty() || !names.iter().any(|n| gone(n)) {
            continue;
        }
        if names.iter().all(|n| gone(n)) {
            out.replace_range(start..end, "");
        } else if let Some((mut items, from, to)) = items(new, id) {
            let local = |i: &str| i.split_whitespace().last().unwrap_or(i).to_owned();
            items.retain(|i| !gone(&local(i)));
            if let Some(new) = written(new, id, &items, width).filter(|_| !items.is_empty()) {
                out.replace_range(from..to, &new);
            }
        }
    }
    out
}

/// Does it come with Python?
pub fn standard(module: &str) -> bool {
    STANDARD.contains(&module.split('.').next().unwrap_or(module))
}

/// Packages that come with Python: a group of their own.
const STANDARD: &[&str] = &[
    "__future__", "abc", "argparse", "array", "ast", "asyncio", "base64", "bisect", "calendar", "collections", "concurrent", "configparser",
    "contextlib", "copy", "csv", "ctypes", "dataclasses", "datetime", "decimal", "difflib", "email", "enum", "errno", "fcntl", "fnmatch",
    "fractions", "functools", "gc", "getpass", "glob", "gzip", "hashlib", "heapq", "hmac", "html", "http", "importlib", "inspect", "io",
    "ipaddress", "itertools", "json", "locale", "logging", "math", "mimetypes", "multiprocessing", "operator", "os", "pathlib", "pickle",
    "platform", "pprint", "queue", "random", "re", "sched", "secrets", "select", "selectors", "shlex", "shutil", "signal", "socket",
    "socketserver", "sqlite3", "ssl", "stat", "statistics", "string", "struct", "subprocess", "sys", "tempfile", "textwrap", "threading",
    "time", "timeit", "tomllib", "traceback", "types", "typing", "unicodedata", "unittest", "urllib", "uuid", "warnings", "weakref", "xml",
    "zipfile", "zlib", "zoneinfo",
    "aifc", "atexit", "audioop", "bdb", "binascii", "builtins", "bz2", "cProfile", "cgi", "chunk", "cmath", "cmd", "code", "codecs", "codeop",
    "colorsys", "compileall", "compression", "contextvars", "copyreg", "crypt", "curses", "dbm", "dis", "distutils", "doctest", "encodings",
    "ensurepip", "faulthandler", "filecmp", "fileinput", "ftplib", "getopt", "gettext", "graphlib", "grp", "idlelib", "imaplib", "keyword",
    "linecache", "lzma", "mailbox", "marshal", "mmap", "modulefinder", "netrc", "nis", "numbers", "opcode", "optparse", "parser", "pdb",
    "pickletools", "pipes", "pkgutil", "plistlib", "poplib", "posix", "posixpath", "profile", "pstats", "pty", "pwd", "pyclbr", "pydoc",
    "quopri", "readline", "reprlib", "resource", "rlcompleter", "runpy", "sets", "shelve", "site", "smtplib", "sndhdr", "spwd", "stringprep",
    "sunau", "symbol", "symtable", "sysconfig", "syslog", "tabnanny", "tarfile", "telnetlib", "termios", "test", "this", "tkinter", "token",
    "tokenize", "trace", "tracemalloc", "tty", "turtle", "venv", "wave", "webbrowser", "winreg", "winsound", "wsgiref", "xmlrpc", "zipapp",
    "zipimport",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn with(path: &str, source: &str, module: &str, name: &str) -> String {
        let text = Text::read(path, source.into()).unwrap();
        one(&text, &Take { module: module.into(), name: name.into(), alias: None, typed: false }, 79)
    }

    #[test]
    fn a_name_joins_the_list_that_is_there() {
        assert_eq!(with("a.py", "from kit.a import B, c\n\nx = B\n", "kit.a", "beta"), "from kit.a import B, beta, c\n\nx = B\n");
        assert_eq!(with("a.js", "import {a, c} from './m.js';\nf();\n", "./m.js", "b"), "import {a, b, c} from './m.js';\nf();\n");
        assert_eq!(with("a.js", "import {\n  a,\n  c,\n} from './m.js';\nf();\n", "./m.js", "d"), "import {\n  a,\n  c,\n  d,\n} from './m.js';\nf();\n");
    }

    #[test]
    fn a_new_import_goes_with_its_own() {
        let new = with("a.py", "\"\"\"A.\"\"\"\n\nimport os\nfrom pathlib import Path\n\nfrom kit.a import b\nfrom kit.z import c\n\nx = 1\n", "kit.m", "d");
        assert!(new.contains("from kit.a import b\nfrom kit.m import d\nfrom kit.z import c\n"), "{new}");
        let new = with("a.py", "import os\n\nx = 1\n", "kit.m", "d");
        assert_eq!(new, "import os\n\nfrom kit.m import d\n\nx = 1\n");
        let new = with("a.js", "// What it is.\n\nconst a = 1\n", "./m", "d");
        assert_eq!(new, "// What it is.\n\nimport { d } from './m'\n\nconst a = 1\n");
    }

    #[test]
    fn a_list_folded_by_hand_keeps_its_lines() {
        let new = with("a.py", "from kit.a import (\n    call,\n    RUN, get_a, get_b,\n    keep, take,\n)\n\nx = 1\n", "kit.a", "beta");
        assert_eq!(new, "from kit.a import (\n    call,\n    RUN, get_a, get_b,\n    keep, take, beta,\n)\n\nx = 1\n");
    }

    #[test]
    fn a_whole_module_has_one_name() {
        let with = |path: &str, source: &str, module: &str, name: &str| {
            let text = Text::read(path, source.into()).unwrap();
            one(&text, &Take { module: module.into(), name: String::new(), alias: Some(name.into()), typed: false }, 79)
        };
        assert_eq!(with("a.py", "import os\nimport re\n\nx = 1\n", "sys", "sys"), "import os\nimport re\nimport sys\n\nx = 1\n");
        assert!(with("a.py", "import os\n\nx = 1\n", "numpy", "np").contains("import numpy as np\n"));
        assert!(with("a.js", "import { a } from './a.js';\n\na();\n", "node:fs", "fs").contains("import * as fs from 'node:fs';\n"));
    }

    #[test]
    fn what_nothing_reads_goes() {
        let read = |s: &str| Text::read("a.js", s.into()).unwrap();
        let old = read("import { a, b } from './m'\nimport { c } from './n'\n// a and c\na(b, c)\n");
        let new = read("import { a, b } from './m'\nimport { c } from './n'\n// a and c\nf(b)\n");
        assert_eq!(idle(&old, &new, 80), "import { b } from './m'\n// a and c\nf(b)\n");
    }
}
