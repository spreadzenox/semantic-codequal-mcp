//! Which files a project holds, what each of them is, and the words written in it.
use sci_engine::files;
use std::path::Path;

/// Folders that hold what a tool installed or produced.
const INSTALLED: [&str; 12] = [
    "node_modules", "bower_components", ".git", ".venv", "venv", "site-packages", "__pycache__", "dist", "target", ".next", "Pods",
    "Carthage",
];

/// Folders of other people's code that a project keeps in its own history.
const FOREIGN: [&str; 19] = [
    "vendor", "vendored", "third_party", "third-party", "thirdparty", "3rdparty", "external", "externals", "deps", "compat", "extern",
    "contrib", "pear", "PEAR",
    // Written by a tool.
    "generated", "__generated__", "gen", "autogen", "jar-resources",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Read as code of the project: its declarations are examined.
    Code,
    /// Every word of it counts as a use: pages, scripts, settings, code of others.
    Uses,
    /// Tells people about the code: a name in it is not a use.
    Tells,
    /// Lists written by tools, translations: no name of the code in there.
    Mute,
}

pub fn names(root: &Path) -> std::io::Result<Vec<String>> {
    let listing = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"];
    let mut out: Vec<String> = match files::git(root, &listing) {
        Some(out) => out.split(|b| *b == 0).filter(|n| !n.is_empty()).map(|n| String::from_utf8_lossy(n).into_owned()).collect(),
        None => walk(root)?,
    };
    // `src/main/java/shop/target/`: a package, not what a build made.
    let own = |p: &str| matches!(extension(p), "java" | "kt" | "swift") && (p.starts_with("src/") || p.contains("/src/"));
    out.retain(|p| own(p) || !p.split('/').rev().skip(1).any(|d| INSTALLED.contains(&d)));
    out.sort_unstable();
    Ok(out)
}

fn walk(root: &Path) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![(String::new(), std::fs::read_dir(root)?)];
    while let Some((folder, entries)) = stack.pop() {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{folder}{name}");
            // Links are not followed: the same file twice, or for ever.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if !INSTALLED.contains(&name.as_str()) {
                        if let Ok(entries) = std::fs::read_dir(entry.path()) {
                            stack.push((path + "/", entries));
                        }
                    }
                }
                _ => out.push(path),
            }
        }
    }
    Ok(out)
}

fn extension(path: &str) -> &str {
    path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or("", |(_, e)| e)
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Name of a file without what follows its first dot.
pub fn stem(path: &str) -> &str {
    let name = file_name(path);
    name.split('.').find(|s| !s.is_empty()).unwrap_or(name)
}

pub fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// Pictures and the like, which are not worth opening.
pub fn opaque(path: &str) -> bool {
    files::opaque(path)
}

pub fn what(path: &str, source: &str) -> What {
    let name = file_name(path);
    let lower = name.to_ascii_lowercase();
    let folders = || path.split('/').rev().skip(1);
    if lower.ends_with(".lock") || lower.ends_with("-lock.json") || lower.ends_with("-lock.yaml")
        || matches!(lower.as_str(), "go.sum" | "npm-shrinkwrap.json" | "gradle.lockfile")
        || lower == "strings.xml" && folders().any(|d| d.starts_with("values-"))
        || lower.ends_with(".map") || lower.ends_with(".min.css")
    {
        return What::Mute;
    }
    let ext = extension(&lower);
    let told = folders().any(|d| matches!(d.to_ascii_lowercase().as_str(), "locales" | "locale" | "i18n" | "lang" | "translations" | "l10n" | "languages"));
    if matches!(ext, "po" | "pot" | "xlf" | "xliff" | "resx" | "strings" | "stringsdict" | "xcstrings" | "pbxproj" | "iml" | "arb" | "csv" | "tsv" | "svg" | "log" | "snap")
        || told && (matches!(ext, "json" | "yml" | "yaml") || ext == "php" && !source.contains("->") && !source.contains("function "))
    {
        return What::Mute;
    }
    let code = sci_langs::lang_of(path, source).is_some();
    if !code && (matches!(ext, "md" | "txt" | "rst" | "adoc" | "asciidoc" | "tex" | "org" | "1" | "3" | "5" | "8")
        && !lower.starts_with("requirements") && !lower.starts_with("cmakelists")
        || lower.starts_with("license") || lower.starts_with("changelog") || lower.starts_with("changes"))
    {
        return What::Tells;
    }
    // `mumble_fr.ts`: translations of Qt, not TypeScript.
    if ext == "ts" && source.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
        return What::Mute;
    }
    // `/*! library v1.2 */`, `@license`: a library copied as it is.
    let served = folders().any(|d| matches!(d, "static" | "public" | "assets" | "www" | "js"));
    let copied = matches!(ext, "js" | "mjs" | "cjs") && {
        let head = source.get(..source.floor_char_boundary(1200)).unwrap_or("");
        // A module that takes its neighbours is the project's own, whatever its licence.
        let ours = head.contains("from \"../") || head.contains("from '../") || head.contains("from \"./") || head.contains("from './");
        head.trim_start().starts_with("/*!") && !ours || (head.contains("@license") || head.contains("@preserve")) && !ours || served && folders().any(|d| matches!(d, "lib" | "libs" | "plugins"))
    };
    if copied {
        return What::Uses;
    }
    // Samples and settings of a tool; code written by flex and bison, by SwiftGen and its like.
    let head = source.get(..source.floor_char_boundary(400)).unwrap_or("");
    let written = source.contains("FLEX_SCANNER") || source.contains("YYBISON") || head.contains("Generated using ") || lower.ends_with(".generated.swift");
    // `src/main/java/shop/compat/`: a package of the project.
    let package = matches!(ext, "java" | "kt").then(|| path.find("src/")).flatten();
    let c = matches!(ext, "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m");
    let foreign = |d: &str| FOREIGN.contains(&d) || c && matches!(d, "ext" | "3rd") || d.len() > 1 && d.starts_with('.') && d != "..";
    // The project that this one was made from, as it came: `upstream/`.
    let forked = path.starts_with("upstream/");
    let kept = forked || folder(path).split('/').any(foreign) && package.is_none_or(|at| path[..at].split('/').any(foreign) || path[at..].contains("/generated/"));
    // Go leaves out the files whose name starts with `_`: models to copy.
    if written || kept || ext == "go" && name.starts_with('_') {
        return What::Uses;
    }
    // Pages that hold code: their text is not in the tree.
    let page = sci_langs::is_page(&lower) || lower.ends_with(".blade.php") || ext == "phtml" || ext == "inc" || lower.ends_with(".d.ts") || lower.ends_with(".gemspec");
    if page || !code || files::generated(source) {
        return What::Uses;
    }
    What::Code
}

/// Code that checks other code, by where it stands.
pub fn is_test(path: &str) -> bool {
    sci_uast::is_test(path)
}

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Words with their place. `!` and `?` belong to a name of Ruby.
pub fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut from = 0;
    std::iter::from_fn(move || loop {
        let rest = &text[from..];
        let at = from + rest.find(is_word)?;
        let tail = &text[at..];
        let mut end = at + tail.find(|c| !is_word(c)).unwrap_or(tail.len());
        from = end;
        let after = text.as_bytes().get(end + 1);
        if matches!(text.as_bytes().get(end), Some(b'!' | b'?')) && !matches!(after, Some(b'=' | b'.' | b':')) {
            end += 1;
        }
        return Some((at, &text[at..end]));
    })
}

/// Fixed text a `#define` pastes a name together with: `true` when it stands
/// before a `##` (a name begins with it), else it stands after (a name ends
/// with it), and the line of the `#define`. Text under four letters, a
/// parameter's own name and a piece between two pastings say nothing.
pub fn pastes(text: &str) -> Vec<(bool, String, u32)> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate().peekable();
    while let Some((n, line)) = lines.next() {
        let mut logical = line.to_owned();
        while logical.ends_with('\\') && lines.peek().is_some() {
            logical.pop();
            logical += lines.next().unwrap().1;
        }
        let Some(rest) = logical.trim_start().strip_prefix('#').map(str::trim_start).and_then(|r| r.strip_prefix("define")) else { continue };
        if !matches!(rest.as_bytes().first(), Some(b' ' | b'\t')) {
            continue;
        }
        let rest = rest.trim_start();
        let name_end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (name, tail) = rest.split_at(name_end);
        if name.is_empty() {
            continue;
        }
        let (params, body) = if tail.starts_with('(') {
            match tail.find(')') {
                Some(at) => (&tail[1..at], &tail[at + 1..]),
                None => continue,
            }
        } else {
            ("", tail)
        };
        let params: Vec<&str> = params.split(',').map(|p| p.trim()).collect();
        let mut at = 0;
        while let Some(i) = body[at..].find("##").map(|i| at + i) {
            let before = body[..i].trim_end();
            let start = before.char_indices().rev().take_while(|(_, c)| word(*c)).last().map_or(before.len(), |(j, _)| j);
            let before_word = &before[start..];
            let after = body[i + 2..].trim_start();
            let after_end = after.find(|c| !word(c)).unwrap_or(after.len());
            let after_word = &after[..after_end];
            if before_word.len() >= 4 && !params.contains(&before_word) && !before[..start].trim_end().ends_with("##") {
                out.push((true, before_word.to_owned(), n as u32 + 1));
            }
            if after_word.len() >= 4 && !params.contains(&after_word) && !after[after_end..].trim_start().starts_with("##") {
                out.push((false, after_word.to_owned(), n as u32 + 1));
            }
            at = i + 2;
        }
    }
    out
}

/// `load_all`, `loadAll`, `LoadAll2`: nobody writes such a word in a sentence.
pub fn compound(word: &str) -> bool {
    let mut lower = false;
    for c in word.chars() {
        if c == '_' || c.is_ascii_digit() || lower && c.is_uppercase() {
            return true;
        }
        lower |= c.is_lowercase();
    }
    false
}

/// How a language writes its comments and its texts.
#[derive(Clone, Copy, Default)]
pub struct Form {
    /// `#` starts a comment.
    pub hash: bool,
    pub rust: bool,
    pub php: bool,
    /// `/…/` is a pattern.
    pub regex: bool,
    /// `\` is a plain character between back quotes.
    pub go: bool,
    /// `R"(…)"` and `#"…"#`.
    pub raw: bool,
}

/// Where the comments of a source stand. Strings are followed only to know
/// what is not a comment; a doubt leaves the text outside of comments.
pub fn comments(source: &str, form: Form) -> Vec<(usize, usize)> {
    let Form { hash, rust, php, regex, go, raw } = form;
    let b = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    // Last character that is not a space: tells a division from a pattern.
    let mut last = b'\n';
    let line_end = |from: usize| source[from..].find('\n').map_or(b.len(), |n| from + n);
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied().unwrap_or(0);
        if (hash || php && next != b'[') && c == b'#' {
            let end = line_end(i);
            out.push((i, end));
            i = end;
            continue;
        }
        if !hash && c == b'/' && next == b'/' {
            let end = line_end(i);
            out.push((i, end));
            i = end;
            continue;
        }
        if !hash && c == b'/' && next == b'*' {
            // One that never ends is not one: a text was read wrong before it.
            let Some(end) = source[i + 2..].find("*/").map(|n| i + n + 4) else {
                i += 2;
                continue;
            };
            out.push((i, end));
            i = end;
            continue;
        }
        if hash && b[i..].starts_with(b"=begin") && (i == 0 || b[i - 1] == b'\n') {
            let end = source[i..].find("\n=end").map_or(b.len(), |n| i + n + 5);
            out.push((i, end));
            i = end;
            continue;
        }
        if regex && c == b'/' && b"\n(,=:[!&|?{};+".contains(&last) {
            let mut at = i + 1;
            let mut class = false;
            while at < b.len() && b[at] != b'\n' && (class || b[at] != b'/') {
                match b[at] {
                    b'\\' => at += 1,
                    b'[' => class = true,
                    b']' => class = false,
                    _ => {}
                }
                at += 1;
            }
            last = b'/';
            i = at + 1;
            continue;
        }
        let long = |mark: &str| b[i..].starts_with(mark.as_bytes());
        // `R"js( … )js"`
        if raw && long("R\"") {
            if let Some(open) = b[i + 2..].iter().take(18).position(|c| *c == b'(') {
                let end = format!("){}\"", source.get(i + 2..i + 2 + open).unwrap_or(""));
                i = source[i + 2 + open..].find(&end).map_or(b.len(), |n| i + 2 + open + n + end.len());
                last = b'"';
                continue;
            }
        }
        if raw && long("#\"") {
            i = source[i + 2..].find("\"#").map_or(b.len(), |n| i + n + 4);
            last = b'"';
            continue;
        }
        if hash && long("'''") || !rust && !php && !regex && long("\"\"\"") {
            let mark = &source[i..i + 3];
            i = source[i + 3..].find(mark).map_or(b.len(), |n| i + n + 6);
            last = b'"';
            continue;
        }
        if matches!(c, b'"' | b'`') || c == b'\'' && !(rust && !(next == b'\\' || b.get(i + 2) == Some(&b'\''))) {
            let mut at = i + 1;
            while at < b.len() && b[at] != c {
                // A plain string ends with its line: an apostrophe in a page is not one.
                if b[at] == b'\n' && c != b'`' && !rust && !hash && !php {
                    break;
                }
                at += 1 + usize::from(b[at] == b'\\' && !(go && c == b'`'));
            }
            i = at + 1;
            last = c;
            continue;
        }
        if !c.is_ascii_whitespace() || c == b'\n' && last == b'\n' {
            last = c;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_are_told_from_strings() {
        let of = |s: &str| comments(s, Form { regex: true, ..Form::default() }).iter().map(|(a, b)| s[*a..*b].to_owned()).collect::<Vec<_>>();
        assert_eq!(of("a('//x') // yes\nb = /[/'\"]\\//; /* two\nlines */ c"), ["// yes", "/* two\nlines */"]);
        assert_eq!(of("a = b / c; d = `//` + '\\'' // z"), ["// z"]);
        let rust = "fn a<'a>(x: &'a str) { '\"'; } // z";
        assert_eq!(comments(rust, Form { rust: true, ..Form::default() }), [(rust.len() - 4, rust.len())]);
        let python = "a = \"#\" # one\n'''# not'''\n";
        let go = "a := `C:\\` + \"/*\" // z";
        assert_eq!(comments(go, Form { go: true, ..Form::default() }), [(go.len() - 4, go.len())]);
        let cpp = "a = R\"js(it's /* \")js\"; b(); // z";
        assert_eq!(comments(cpp, Form { raw: true, ..Form::default() }), [(cpp.len() - 4, cpp.len())]);
        assert_eq!(comments(python, Form { hash: true, ..Form::default() }).len(), 1);
    }

    #[test]
    fn words_and_files() {
        assert_eq!(words("a.save! if b? && c != d2").map(|w| w.1).collect::<Vec<_>>(), ["a", "save!", "if", "b?", "c", "d2"]);
        assert!(compound("loadAll") && compound("load_all") && !compound("Load") && !compound("load"));
        assert_eq!(what("a/README.md", ""), What::Tells);
        assert_eq!(what("web/a.html", ""), What::Uses);
        assert_eq!(what("web/a.vue", "<p @click='go'>x</p><script>function go() {}</script>"), What::Uses);
        assert_eq!(what("a.py", "x = 1"), What::Code);
        assert_eq!(what("vendor/a.py", "x = 1"), What::Uses);
        assert!(is_test("a/tests/b.py") && is_test("a/B.test.jsx") && !is_test("a/latest.py") && is_test("X/FooTests.cs") && !is_test("contest.php"));
        assert!(!is_test("packages/pytest/src/demo_pytest/plugin.py") && !is_test("unittest/src/demo_unittest/__init__.py") && is_test("a/test_x.py") && is_test("a/x.spec.ts"));
    }
}
