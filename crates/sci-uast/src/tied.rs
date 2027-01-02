//! Code whose words mean another thing in another file: `import.meta.url`,
//! `__dirname`, `include_str!("a.txt")`. Two copies of it are not the same
//! function: each reads what is beside it.
use crate::Lang;

/// How far the words keep their meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Within {
    File,
    Folder,
    /// What is built as one: `import.meta.env`, `env!("CARGO_MANIFEST_DIR")`.
    Package,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tie {
    /// The words, to tell a person.
    pub word: &'static str,
    pub within: Within,
}

impl Tie {
    /// Do the words mean the same in these two files? `package`: are both of one?
    pub fn holds(&self, a: &str, b: &str, package: bool) -> bool {
        let folder = |p: &str| p.rfind(['/', '\\']).map_or(0, |i| i);
        a == b
            || match self.within {
                Within::File => false,
                Within::Folder => a[..folder(a)] == b[..folder(b)],
                Within::Package => package,
            }
    }
}

type Row = (&'static str, Within);

/// The narrowest first: the first that is there is told.
fn words(lang: Lang) -> &'static [Row] {
    use Within::{File, Folder, Package};
    match lang {
        Lang::JavaScript | Lang::TypeScript => &[
            ("import.meta.dirname", Folder), ("import.meta.env", Package), ("import.meta", File),
            ("__filename", File), ("__dirname", Folder), ("require.resolve", Folder), ("module.paths", Folder),
        ],
        Lang::Python => &[("__file__", File), ("__name__", File), ("__spec__", File), ("__package__", Folder)],
        Lang::Php => &[("__FILE__", File), ("__LINE__", File), ("__DIR__", Folder)],
        Lang::Ruby => &[("__FILE__", File), ("__LINE__", File), ("__dir__", Folder), ("require_relative", Folder)],
        Lang::Rust => &[
            ("file!", File), ("line!", File), ("column!", File), ("module_path!", File),
            ("include_str!", Folder), ("include_bytes!", Folder), ("include!", Folder), ("env!", Package), ("option_env!", Package),
        ],
        Lang::Go => &[("runtime.Caller", File), ("runtime.Callers", File)],
        Lang::CSharp => &[("CallerFilePath", File), ("CallerLineNumber", File), ("GetExecutingAssembly", Package)],
        Lang::Java | Lang::Kotlin => &[("getResource", Folder), ("getResourceAsStream", Folder), ("getResources", Folder)],
        Lang::Swift => &[
            ("#file", File), ("#filePath", File), ("#fileID", File), ("#line", File), ("#column", File), ("Bundle.module", Package),
        ],
        Lang::C | Lang::Cpp => &[("__FILE__", File), ("__LINE__", File)],
    }
}

/// What ties this code to the place it is written in, the narrowest first.
/// Comments and plain texts say nothing.
pub fn tied(lang: Lang, code: &str) -> Option<Tie> {
    let said = spoken(lang, code);
    let mut found: Vec<Tie> = Vec::new();
    for (word, within) in words(lang) {
        // `import.meta` alone, not the start of what another row says.
        let other = |next: &str| *word == "import.meta" && [".dirname", ".env"].iter().any(|w| next.strip_prefix(w).is_some_and(|n| !n.starts_with(part)));
        if whole(&said, word).any(|i| !other(&said[i + word.len()..])) {
            found.push(Tie { word, within: *within });
        }
    }
    let folder = |word| Tie { word, within: Within::Folder };
    if matches!(lang, Lang::JavaScript | Lang::TypeScript) && ["import(", "require("].iter().any(|w| beside(&said, code, w)) {
        found.push(folder("import(\"./…\")"));
    }
    if lang == Lang::Python && said.lines().any(|l| l.trim_start().strip_prefix("from ").is_some_and(|l| l.trim_start().starts_with('.'))) {
        found.push(folder("from . import"));
    }
    if lang == Lang::Go && code.lines().any(|l| l.trim_start().starts_with("//go:embed ")) {
        found.push(folder("//go:embed"));
    }
    found.into_iter().min_by_key(|t| match t.within {
        Within::File => 0,
        Within::Folder => 1,
        Within::Package => 2,
    })
}

fn part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Where the word is, and is not a part of another one.
fn whole<'a>(said: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    said.match_indices(word).map(|(i, _)| i).filter(move |i| !said[i + word.len()..].starts_with(part) && (!word.starts_with(part) || !said[..*i].ends_with(part)))
}

/// Words that ask which function they are in, who called it, or for all its
/// variables: each time one is written.
pub fn callers(lang: Lang, code: &str) -> Vec<&'static str> {
    let all: &[&str] = match lang {
        Lang::Python => &["eval(", "exec(", "globals(", "locals(", "vars()", "_getframe", "currentframe", "inspect.stack", "stacklevel"],
        Lang::JavaScript | Lang::TypeScript => &["eval(", "arguments", "new.target"],
        Lang::Ruby => &["eval", "binding", "caller", "caller_locations", "__method__", "local_variables"],
        Lang::Php => &["eval(", "func_get_args", "func_num_args", "func_get_arg", "get_defined_vars", "compact(", "extract(", "__FUNCTION__", "__METHOD__", "debug_backtrace"],
        Lang::CSharp => &["GetCurrentMethod", "GetCallingAssembly", "StackTrace", "StackFrame"],
        Lang::Java | Lang::Kotlin => &["getStackTrace", "StackWalker"],
        Lang::Swift => &["#function"],
        Lang::Rust => &["Location::caller"],
        Lang::C | Lang::Cpp => &["va_start", "alloca"],
        Lang::Go => &[],
    };
    // Few files have one, and most of the time goes into taking the texts out.
    let there: Vec<&&str> = all.iter().filter(|w| code.contains(**w)).collect();
    if there.is_empty() {
        return Vec::new();
    }
    let said = spoken(lang, code);
    // `eval(` ends where the word does.
    there.into_iter().flat_map(|w| {
        let name = w.trim_end_matches(['(', ')']);
        let count = whole(&said, name).filter(|i| said[*i..].starts_with(*w)).filter(|i| name != "arguments" || !said[..*i].ends_with('.') && !said[*i + name.len()..].starts_with(':')).count();
        std::iter::repeat_n(name, count)
    }).collect()
}

/// `require('./rules')`: a path from the folder of the file.
fn beside(said: &str, code: &str, call: &str) -> bool {
    said.match_indices(call).any(|(i, _)| {
        let whole = !said[..i].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'));
        let path = code[i + call.len()..].trim_start();
        whole && path.strip_prefix(['"', '\'', '`']).is_some_and(|p| p.starts_with('.'))
    })
}

/// The code, byte for byte as long, without its comments and its texts. A text
/// that may hold code, `"${here}"`, stays.
pub fn spoken(lang: Lang, code: &str) -> String {
    let line: &[&str] = match lang {
        Lang::Python | Lang::Ruby => &["#"],
        Lang::Php => &["//", "#"],
        _ => &["//"],
    };
    let block = !matches!(lang, Lang::Python | Lang::Ruby);
    let blank = |s: &str| s.chars().map(|c| if c == '\n' { "\n".to_owned() } else { " ".repeat(c.len_utf8()) }).collect::<String>();
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    while let Some(c) = code[at..].chars().next() {
        let rest = &code[at..];
        let comment = line.iter().any(|m| rest.starts_with(m)) && !(lang == Lang::Php && rest.starts_with("#["));
        let len = if comment {
            rest.find('\n').unwrap_or(rest.len())
        } else if block && rest.starts_with("/*") {
            rest[2..].find("*/").map_or(rest.len(), |i| i + 4)
        } else if c == '"' || c == '`' || c == '\'' && lang != Lang::Rust {
            let long = ["\"\"\"", "'''"].into_iter().find(|q| rest.starts_with(q));
            let quote = long.unwrap_or(&rest[..1]);
            let len = closed(rest, quote);
            if ["{", "\\("].iter().any(|open| rest[..len].contains(open)) {
                out += &rest[..len];
                at += len;
                continue;
            }
            len
        } else if lang == Lang::Rust && rest.starts_with("'\"'") {
            3
        } else {
            out.push(c);
            at += c.len_utf8();
            continue;
        };
        out += &blank(&rest[..len]);
        at += len;
    }
    out
}

/// Where the text that starts here ends, its quotes counted.
fn closed(rest: &str, quote: &str) -> usize {
    let mut at = quote.len();
    while at < rest.len() {
        if rest[at..].starts_with(quote) {
            return at + quote.len();
        }
        let mut chars = rest[at..].chars();
        let c = chars.next().unwrap_or(' ');
        at += c.len_utf8();
        if c == '\\' {
            at += chars.next().map_or(0, char::len_utf8);
        } else if c == '\n' && quote.len() == 1 && quote != "`" && quote != "\"" {
            // An apostrophe that opened nothing.
            return at;
        }
    }
    rest.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(lang: Lang, code: &str) -> Option<Within> {
        tied(lang, code).map(|t| t.within)
    }

    #[test]
    fn javascript() {
        for lang in [Lang::JavaScript, Lang::TypeScript] {
            for code in ["new URL('./rules.json', import.meta.url)", "import.meta.filename", "`${import.meta.url}`", "import.meta.glob('./*.js')", "open(__filename)"] {
                assert_eq!(of(lang, code), Some(Within::File), "{code}");
            }
            for code in ["join(import.meta.dirname, 'a')", "join(__dirname, 'a')", "require.resolve('./a')", "require('./a.json')", "await import(\"../a\")"] {
                assert_eq!(of(lang, code), Some(Within::Folder), "{code}");
            }
            assert_eq!(of(lang, "import.meta.env.VITE_URL"), Some(Within::Package));
            for code in ["// import.meta.url", "log('see __dirname')", "await import('zod')", "my__dirname", "o.require('./a')", "/* __filename */ f()"] {
                assert_eq!(of(lang, code), None, "{code}");
            }
        }
    }

    #[test]
    fn python_php_and_ruby() {
        assert_eq!(of(Lang::Python, "Path(__file__).parent / 'a'"), Some(Within::File));
        assert_eq!(of(Lang::Python, "from .rules import RATE"), Some(Within::Folder));
        assert_eq!(of(Lang::Python, "x = 1  # __file__"), None);
        assert_eq!(of(Lang::Php, "require __DIR__ . '/a.php';"), Some(Within::Folder));
        assert_eq!(of(Lang::Php, "basename(__FILE__)"), Some(Within::File));
        assert_eq!(of(Lang::Ruby, "File.join(__dir__, 'a')"), Some(Within::Folder));
        assert_eq!(of(Lang::Ruby, "require_relative 'a'"), Some(Within::Folder));
        assert_eq!(of(Lang::Ruby, "File.read(__FILE__)"), Some(Within::File));
    }

    #[test]
    fn rust_and_go() {
        assert_eq!(of(Lang::Rust, "let q = '\"'; println!(\"{}\", file!())"), Some(Within::File));
        assert_eq!(of(Lang::Rust, "let a: &'a str = include_str!(\"a.txt\");"), Some(Within::Folder));
        assert_eq!(of(Lang::Rust, "Path::new(env!(\"CARGO_MANIFEST_DIR\"))"), Some(Within::Package));
        assert_eq!(of(Lang::Rust, "profile!(1)"), None);
        assert_eq!(of(Lang::Go, "_, file, _, ok := runtime.Caller(0)"), Some(Within::File));
        assert_eq!(of(Lang::Go, "//go:embed rules.json\nvar rules []byte"), Some(Within::Folder));
    }

    #[test]
    fn csharp_java_kotlin_and_swift() {
        assert_eq!(of(Lang::CSharp, "void F([CallerFilePath] string p = \"\") {}"), Some(Within::File));
        assert_eq!(of(Lang::CSharp, "Assembly.GetExecutingAssembly().Location"), Some(Within::Package));
        assert_eq!(of(Lang::Java, "getClass().getResourceAsStream(\"a.txt\")"), Some(Within::Folder));
        assert_eq!(of(Lang::Kotlin, "javaClass.getResource(\"a.txt\")"), Some(Within::Folder));
        assert_eq!(of(Lang::Swift, "URL(fileURLWithPath: #file)"), Some(Within::File));
        assert_eq!(of(Lang::Swift, "Bundle.module.url(forResource: \"a\")"), Some(Within::Package));
        assert_eq!(of(Lang::Swift, "#available(iOS 17, *)"), None);
    }

    #[test]
    fn what_holds_where() {
        let tie = |within| Tie { word: "", within };
        assert!(tie(Within::Folder).holds("a/x.js", "a/y.js", false) && !tie(Within::Folder).holds("a/x.js", "b/x.js", true));
        assert!(tie(Within::Package).holds("a/x.js", "b/x.js", true) && !tie(Within::Package).holds("a/x.js", "b/x.js", false));
        assert!(!tie(Within::File).holds("a/x.js", "a/y.js", true) && tie(Within::File).holds("a/x.js", "a/x.js", false));
    }

    #[test]
    fn as_long_as_the_code() {
        for code in ["f('é', \"x\\\"y\") // à\n/* ü", "it's", "'''a\nb''' + `c", "\"", "\\"] {
            for lang in [Lang::Python, Lang::JavaScript, Lang::Rust, Lang::Php] {
                assert_eq!(spoken(lang, code).len(), code.len(), "{code}");
            }
        }
    }
}
