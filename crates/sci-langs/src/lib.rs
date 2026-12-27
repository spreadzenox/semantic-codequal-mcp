//! Which adapter reads which file. One feature per language crate, so that a
//! language can be built and measured alone.
use sci_uast::{Adapter, Lang, Tree};

/// Language of a path, from its extension; `.h` and `.inc` are decided by their content.
pub fn lang_of(path: &str, source: &str) -> Option<Lang> {
    let file = path.rsplit(['/', '\\']).next()?;
    Some(match file.rsplit_once('.').map(|(_, e)| e) {
        Some("py" | "pyi") => Lang::Python,
        Some("ts" | "mts" | "cts" | "tsx") => Lang::TypeScript,
        Some("js" | "mjs" | "cjs" | "jsx") => Lang::JavaScript,
        Some("go") => Lang::Go,
        Some("rs") => Lang::Rust,
        Some("c") => Lang::C,
        Some("cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "ipp" | "tpp" | "inl") => {
            Lang::Cpp
        }
        Some("h") if cpp_header(source) => Lang::Cpp,
        Some("h") => Lang::C,
        Some("cs") => Lang::CSharp,
        Some("rb" | "rake" | "gemspec") => Lang::Ruby,
        Some("php" | "phtml") => Lang::Php,
        // Extensions other languages use too: the first line decides.
        Some("inc" | "module" | "install" | "theme") if source.trim_start().starts_with("<?php") => Lang::Php,
        _ if matches!(file, "Rakefile" | "Gemfile") => Lang::Ruby,
        _ => return None,
    })
}

/// Is this path worth opening: some content makes it a file of a known language.
pub fn may_read(path: &str) -> bool {
    lang_of(path, "<?php").is_some()
}

fn cpp_header(source: &str) -> bool {
    source.lines().map(str::trim_start).any(|line| {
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
    })
}

/// The adapter of `path`, if its language is compiled in.
pub fn adapter(path: &str, source: &str) -> Option<Box<dyn Adapter>> {
    Some(match lang_of(path, source)? {
        #[cfg(feature = "python")]
        Lang::Python => Box::new(sci_lang_python::Python),
        #[cfg(feature = "typescript")]
        Lang::TypeScript if path.ends_with(".tsx") => Box::new(sci_lang_typescript::Tsx),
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
        #[cfg(feature = "ruby")]
        Lang::Ruby => Box::new(sci_lang_ruby::Ruby),
        #[cfg(feature = "php")]
        Lang::Php => Box::new(sci_lang_php::Php),
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}

/// Read one file; `None` when no adapter compiled in knows its extension.
pub fn read(path: &str, source: &str) -> Option<Tree> {
    let adapter = adapter(path, source)?;
    sci_uast::fuel::start(source.len());
    Some(adapter.read(source))
}
