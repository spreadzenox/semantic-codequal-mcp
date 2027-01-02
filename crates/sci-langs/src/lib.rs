//! Which adapter reads which file. One feature per language crate, so that a
//! language can be built and measured alone.
pub mod page;
pub mod script;

pub use page::{code, is_page};
pub use script::unsure;
use sci_uast::{Adapter, Lang, Tree};

/// C++ source extensions, module interface and implementation units included.
pub const CPP_EXTS: [&str; 16] = ["cc", "cpp", "cxx", "c++", "hpp", "hh", "hxx", "ipp", "tpp", "inl", "ixx", "cppm", "ccm", "cxxm", "mxx", "c++m"];

/// Whether a path is a C++ module unit by its extension.
pub fn is_module(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| matches!(e, "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m"))
}

/// Those that a whole name says.
fn by_name(file: &str) -> Option<Lang> {
    matches!(file, "Rakefile" | "Gemfile").then_some(Lang::Ruby)
}

/// Language of a path, from its extension; `.h`, `.inc` and pages are decided by their content,
/// and a script without an extension by its first line.
pub fn lang_of(path: &str, source: &str) -> Option<Lang> {
    let file = path.rsplit(['/', '\\']).next()?;
    Some(match file.rsplit_once('.').map(|(_, e)| e) {
        Some("py" | "pyi") => Lang::Python,
        Some("ts" | "mts" | "cts" | "tsx") => Lang::TypeScript,
        Some("js" | "mjs" | "cjs" | "jsx") => Lang::JavaScript,
        Some("go") => Lang::Go,
        Some("rs") => Lang::Rust,
        Some("c") => Lang::C,
        Some(e) if CPP_EXTS.contains(&e) => Lang::Cpp,
        Some("h") if cpp_header(source) => Lang::Cpp,
        Some("h") => Lang::C,
        Some("swift") => Lang::Swift,
        Some("cs") => Lang::CSharp,
        Some("java") => Lang::Java,
        Some("kt" | "kts") => Lang::Kotlin,
        Some("rb" | "rake" | "gemspec") => Lang::Ruby,
        Some("php" | "phtml") => Lang::Php,
        // Extensions other languages use too: the first line decides.
        Some("inc" | "module" | "install" | "theme") if source.trim_start().starts_with("<?php") => Lang::Php,
        _ if is_page(file) => return page::lang(file, source),
        Some(_) => return by_name(file),
        None => match by_name(file) {
            Some(lang) => lang,
            None => return script::asked(source).and_then(|a| if let script::Asked::Read(lang) = a { Some(lang) } else { None }),
        },
    })
}

/// Is this path worth opening: some content makes it a file of a known language. Not
/// those that only their first line can tell: see [`unsure`].
pub fn may_read(path: &str) -> bool {
    is_page(path) || lang_of(path, "<?php").is_some()
}

fn cpp_header(source: &str) -> bool {
    if source.lines().map(str::trim_start).any(|line| {
        [
            "class ",
            "template",
            "namespace ",
            "using ",
            "public:",
            "private:",
            "protected:",
        ]
        .iter()
        .any(|word| line.starts_with(word))
            || line.contains("std::")
    }) {
        return true;
    }
    // A function in a struct or union body: C holds none there.
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut depth = 0usize;
    let mut body = 0usize;
    let mut seen = false;
    for line in source.lines() {
        if body > 0 && depth >= body && member_function(line) {
            return true;
        }
        // A `(` before the `{` is a function taking the struct as a type, not its body.
        let brace = line.find('{');
        let paren_first = line.find('(').is_some_and(|p| brace.is_none_or(|b| p < b));
        if paren_first {
            seen = false;
        }
        if line.split(|c| !word(c)).any(|w| matches!(w, "struct" | "union" | "class")) && !paren_first {
            seen = true;
        }
        let opens = line.bytes().filter(|b| *b == b'{').count();
        let closes = line.bytes().filter(|b| *b == b'}').count();
        if body == 0 && seen && opens > 0 {
            if member_function(line.split('{').nth(1).unwrap_or("")) {
                return true;
            }
            body = depth + 1;
        }
        depth = depth + opens;
        depth = depth.saturating_sub(closes);
        if line.trim_end().ends_with(';') && opens == 0 {
            seen = false;
        }
        if body > 0 && depth < body {
            body = 0;
            seen = false;
        }
    }
    false
}

/// A member declaration: a name, then `(` and what a declaration can follow it with.
fn member_function(line: &str) -> bool {
    let Some(open) = line.find('(') else { return false };
    if line[open + 1..].starts_with('*') {
        return false;
    }
    let before = line[..open].trim_end();
    let start = before.char_indices().rev().find(|(_, c)| !c.is_alphanumeric() && *c != '_').map_or(0, |(i, c)| i + c.len_utf8());
    let name = &before[start..];
    if name.is_empty() || before[..start].trim_end().ends_with("(*") || matches!(name, "if" | "for" | "while" | "switch" | "sizeof" | "return") {
        return false;
    }
    let Some(close) = line[open..].find(')') else { return false };
    let rest = line[open + close + 1..].trim_start();
    rest.starts_with(['{', ':', ';', '=', '-']) || ["const", "noexcept", "override", "final", "&&", "&"].iter().any(|w| rest.starts_with(w))
}

/// The adapter of `path`, if its language is compiled in.
pub fn adapter(path: &str, source: &str) -> Option<Box<dyn Adapter>> {
    Some(match lang_of(path, source)? {
        #[cfg(feature = "python")]
        Lang::Python => Box::new(sci_lang_python::Python),
        #[cfg(feature = "typescript")]
        Lang::TypeScript if path.ends_with(".tsx") || is_page(path) && page::kind(path, source) == Some("tsx") => Box::new(sci_lang_typescript::Tsx),
        #[cfg(feature = "typescript")]
        Lang::TypeScript => Box::new(sci_lang_typescript::TypeScript),
        #[cfg(feature = "typescript")]
        Lang::JavaScript => Box::new(sci_lang_typescript::JavaScript),
        #[cfg(feature = "go")]
        Lang::Go => Box::new(sci_lang_go::Go),
        #[cfg(feature = "rust")]
        Lang::Rust => Box::new(sci_lang_rust::Rust),
        #[cfg(feature = "c")]
        Lang::C => Box::new(sci_lang_c::C),
        #[cfg(feature = "c")]
        Lang::Cpp => Box::new(sci_lang_c::Cpp),
        #[cfg(feature = "csharp")]
        Lang::CSharp => Box::new(sci_lang_csharp::CSharp),
        #[cfg(feature = "java")]
        Lang::Java => Box::new(sci_lang_java::Java),
        #[cfg(feature = "kotlin")]
        Lang::Kotlin => Box::new(sci_lang_kotlin::Kotlin),
        #[cfg(feature = "swift")]
        Lang::Swift => Box::new(sci_lang_swift::Swift),
        #[cfg(feature = "ruby")]
        Lang::Ruby => Box::new(sci_lang_ruby::Ruby),
        #[cfg(feature = "php")]
        Lang::Php => Box::new(sci_lang_php::Php),
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}

/// Read one file; `None` when no adapter compiled in knows its extension. Of a page,
/// the scripts, where they are. A NUL in the source is a space here, one byte
/// for one, so that a stray one holds no place up and no place moves.
pub fn read(path: &str, source: &str) -> Option<Tree> {
    let adapter = adapter(path, source)?;
    let owned;
    let source = if source.contains('\0') {
        owned = source.replace('\0', " ");
        &owned
    } else {
        source
    };
    sci_uast::fuel::start(source.len());
    Some(adapter.read(&code(path, source)))
}
