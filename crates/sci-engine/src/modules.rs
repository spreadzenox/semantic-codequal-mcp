//! Where an import leads: the module it names, from the top of the project, and the file that is.
use sci_uast::Lang;
use std::path::Path;

/// The path of a module as seen from the top: `./a` or `.a` of a file, `super::a` of a crate.
/// `within`: the modules written inside the file that hold the import, in Rust.
pub(crate) fn from_top(lang: Lang, path: &str, within: &[&str], module: &str) -> String {
    let folder = path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    if lang == Lang::Rust {
        return of_crate(path, within, module);
    }
    if [".", ".."].contains(&module) && lang.family() == Lang::TypeScript || module.starts_with("./") || module.starts_with("../") {
        for part in module.split('/') {
            match part {
                "." | "" => {}
                ".." => drop(parts.pop()),
                part => parts.push(part),
            }
        }
        return parts.join("/");
    }
    let dots = module.len() - module.trim_start_matches('.').len();
    if dots == 0 {
        return module.to_owned();
    }
    parts.truncate(parts.len().saturating_sub(dots - 1));
    parts.extend(module[dots..].split('.').filter(|p| !p.is_empty()));
    parts.join("/")
}

/// `crate::a`, `self::a` and `super::a` by the folders that hold them; the name of another crate stays.
fn of_crate(path: &str, within: &[&str], module: &str) -> String {
    let mut said = module.split(['.', ':']).filter(|p| !p.is_empty()).peekable();
    let stem = path.strip_suffix(".rs").unwrap_or(path);
    let (top, own) = match stem.rfind("src/").filter(|at| *at == 0 || stem.as_bytes()[at - 1] == b'/') {
        Some(at) => stem.split_at(at + 3),
        None => stem.split_at(stem.rfind('/').unwrap_or(0)),
    };
    let mut parts: Vec<&str> = own.split('/').filter(|p| !p.is_empty()).collect();
    if matches!(parts.last(), Some(&"mod" | &"lib" | &"main")) {
        parts.pop();
    }
    parts.extend(within);
    match said.peek() {
        Some(&"crate") => parts.clear(),
        Some(&"self" | &"super") => {}
        _ => return module.to_owned(),
    }
    for part in said {
        match part {
            "crate" | "self" => {}
            "super" => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    parts.splice(0..0, top.split('/').filter(|p| !p.is_empty()));
    parts.join("/")
}

/// The file of the project that a module is, as the file at `from` sees it.
pub(crate) fn file_of(root: &Path, lang: Lang, from: &str, module: &str) -> Option<String> {
    let (ends, plain): (&[&str], String) = match lang.family() {
        Lang::Python => (&[".py", "/__init__.py"], module.replace('.', "/")),
        Lang::Rust => (&[".rs", "/mod.rs", "/lib.rs", "/main.rs"], module.to_owned()),
        Lang::TypeScript => (&[".ts", ".tsx", ".js", ".jsx", ".mjs", "/index.ts", "/index.tsx", "/index.js", "/index.jsx"], module.to_owned()),
        _ => return None,
    };
    let near = || Path::new(from).ancestors().skip(1).filter_map(Path::to_str).map(|d| if d.is_empty() { String::new() } else { format!("{d}/") });
    let mut tried = Vec::new();
    if lang.family() == Lang::TypeScript {
        let bare = [".js", ".jsx", ".mjs", ".ts", ".tsx"].iter().find_map(|e| plain.strip_suffix(e)).unwrap_or(&plain);
        // `@/a` is a file under the sources of its own package.
        let (tops, rest) = match ["@/", "~/"].iter().find_map(|s| bare.strip_prefix(s)) {
            Some(rest) => (near().flat_map(|d| [format!("{d}src/"), d]).collect(), rest.to_owned()),
            None if bare.contains('/') => (vec![String::new()], bare.to_owned()),
            None => (vec![String::new(), "src/".to_owned()], bare.replace('.', "/")),
        };
        tried.push(plain.clone());
        tried.extend(tops.iter().flat_map(|top| ends.iter().map(|e| format!("{top}{rest}{e}")).collect::<Vec<_>>()));
    } else {
        // A script sees the folder it stands in, a package the folder that holds it.
        let tops: Vec<String> = if module.contains('/') || lang == Lang::Rust { vec![String::new()] } else { near().flat_map(|d| [d.clone(), format!("{d}src/")]).collect() };
        tried.extend(tops.iter().flat_map(|top| ends.iter().map(|e| format!("{top}{plain}{e}")).collect::<Vec<_>>()));
    }
    tried.into_iter().find(|p| !p.is_empty() && !p.starts_with('/') && root.join(p).is_file())
}

/// One name for a module that the language itself gives under several.
pub(crate) fn plain(lang: Lang, module: &str) -> String {
    let (top, rest) = module.split_once('.').map_or((module, None), |(top, rest)| (top, Some(rest)));
    match lang.family() {
        Lang::Rust if ["core", "alloc"].contains(&top) => rest.map_or("std".to_owned(), |rest| format!("std.{rest}")),
        Lang::Python if ["typing_extensions", "collections.abc"].contains(&module) => "typing".to_owned(),
        Lang::TypeScript => module.strip_prefix("node:").unwrap_or(module).to_owned(),
        _ => module.to_owned(),
    }
}

/// Whether a library hands on under one module what it holds in another: `bevy::mesh` and `bevy::render`.
pub(crate) fn hands_on(lang: Lang, a: &str, b: &str) -> bool {
    let top = |m: &'_ str| m.split('.').next().map(str::to_owned);
    matches!(lang, Lang::Rust | Lang::Python) && top(a) == top(b) && top(a).is_some_and(|t| t != "std")
}

/// Whether a file of the project is of the crate that `module` starts with.
pub(crate) fn of_the_crate(root: &Path, lang: Lang, path: &str, module: &str) -> bool {
    let top = module.split('.').next().unwrap_or("");
    let named = |line: &str| line.split_once('=').is_some_and(|(key, value)| key.trim() == "name" && value.trim().trim_matches('"').replace('-', "_") == top);
    lang == Lang::Rust && manifest(root, path).is_some_and(|m| m.lines().any(named))
}

/// Whether `other` is the crate of `path`, where `module` is no library: it may hand on what that holds.
pub(crate) fn within(root: &Path, lang: Lang, path: &str, module: &str, other: &str) -> bool {
    let top = module.split(['.', '/']).next().unwrap_or("");
    of_the_crate(root, lang, path, other) && top != "std" && plain(lang, top) != "std" && !manifest(root, path).is_some_and(|m| m.lines().any(|l| l.split(['=', '.', ' ']).next().is_some_and(|key| key.replace('-', "_") == top)))
}

fn manifest(root: &Path, path: &str) -> Option<String> {
    Path::new(path).ancestors().skip(1).find_map(|d| std::fs::read_to_string(root.join(d).join("Cargo.toml")).ok())
}

/// Whether two ways to name a module may lead to one: `@/lib/a` and `app/src/lib/a`, `lodash` and `lodash.get`,
/// `@org/tools` and `packages/tools/src/ask`.
pub(crate) fn may_be_one(a: &str, b: &str) -> bool {
    let parts = |m: &str| -> Vec<String> {
        const NOTHING: [&str; 12] = ["", "@", "~", "src", "index", "__init__", "mod", "py", "ts", "tsx", "js", "rs"];
        let m = if m.starts_with('@') && !m.starts_with("@/") { m.split_once(['/', '.']).map_or(m, |(_, rest)| rest) } else { m };
        m.split(['/', '.']).filter(|p| !NOTHING.contains(p)).map(|p| p.replace('_', "-").to_lowercase()).collect()
    };
    let (a, b) = (parts(a), parts(b));
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    short.is_empty() || long.windows(short.len()).any(|w| w == short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_is_seen_from_the_top() {
        for (lang, path, module, seen) in [
            (Lang::TypeScript, "app/a.ts", "./lib/b", "app/lib/b"), (Lang::TypeScript, "app/x/a.ts", "../b", "app/b"), (Lang::TypeScript, "app/x/a.ts", "..", "app"),
            (Lang::Python, "shop/a.py", ".stock", "shop/stock"), (Lang::Python, "shop/x/a.py", "..stock", "shop/stock"), (Lang::Python, "shop/a.py", "json", "json"),
            (Lang::Rust, "crates/one/src/a/b.rs", "super.c", "crates/one/src/a/c"), (Lang::Rust, "crates/one/src/a/mod.rs", "self.c", "crates/one/src/a/c"),
            (Lang::Rust, "crates/one/src/a.rs", "crate.c", "crates/one/src/c"), (Lang::Rust, "src/a.rs", "serde.de", "serde.de"),
        ] {
            assert_eq!(from_top(lang, path, &[], module), seen, "{path} {module}");
        }
        assert_eq!(from_top(Lang::Rust, "src/a.rs", &["tests"], "super"), "src/a");
    }

    #[test]
    fn a_library_has_several_names_for_one_thing() {
        for (lang, a, b) in [(Lang::Rust, "core.fmt", "std.fmt"), (Lang::Python, "collections.abc", "typing"), (Lang::TypeScript, "node:fs", "fs")] {
            assert_eq!(plain(lang, a), plain(lang, b));
        }
        assert!(hands_on(Lang::Rust, "bevy.mesh", "bevy.render.mesh") && hands_on(Lang::Python, "jax.numpy", "jax.scipy"));
        assert!(!hands_on(Lang::Rust, "std.fmt", "std.io") && !hands_on(Lang::Go, "crypto.rand", "crypto.md5") && !hands_on(Lang::Rust, "anyhow", "eyre"));
    }

    #[test]
    fn two_names_of_one_module() {
        for (a, b) in [("@/lib/a", "app/src/lib/a"), ("lodash", "lodash.get"), ("@org/tools", "packages/tools/src/ask"), ("foo.stock", "packages/foo/src/foo/stock"), ("money", "legacy.money"), ("", "a")] {
            assert!(may_be_one(a, b) && may_be_one(b, a), "{a} {b}");
        }
        for (a, b) in [("legacy.money", "modern.money"), ("app/db", "web/db"), ("math.rand", "crypto.rand"), ("@org/tools", "@org/money")] {
            assert!(!may_be_one(a, b), "{a} {b}");
        }
    }
}
