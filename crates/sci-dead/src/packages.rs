//! Which folders are packages offered to other projects, and how that was decided.
use crate::read::{Decl, Reach};
use crate::{jvm, text};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Library {
    /// Folder of the package, empty for the whole project.
    pub folder: String,
    pub manifest: String,
    pub why: String,
}

/// Its code is C#, which the games that take it compile.
const UNITY: &str = "package.json describes a package of Unity";

/// What the decision reads: manifests, and the files that publish.
pub struct Sources<'a> {
    pub paths: &'a [String],
    /// Text of the manifests and of the files of continuous integration.
    pub texts: &'a HashMap<String, String>,
}

/// Files whose text decides whether something is published.
pub fn tells(path: &str) -> bool {
    let name = text::file_name(path);
    matches!(name, "Cargo.toml" | "package.json" | ".npmignore" | "pyproject.toml" | "setup.py" | "setup.cfg" | "composer.json" | "go.mod" | "CMakeLists.txt" | "Makefile" | "meson.build" | "Gemfile" | "Pipfile" | "Directory.Build.props" | "build.gradle" | "build.gradle.kts" | "pom.xml" | "Package.swift")
        || name.ends_with(".gemspec")
        || name.ends_with(".podspec")
        || name.ends_with(".csproj")
        || name.starts_with("requirements") && (name.ends_with(".txt") || name.ends_with(".in"))
        || path.contains(".github/workflows/")
        || name == ".gitlab-ci.yml"
        || name.eq_ignore_ascii_case("readme.md") && !path.contains('/')
        // A convention plugin, which a build may apply: what it writes decides for it.
        || path.split('/').any(|d| matches!(d, "buildSrc" | "build-logic")) && (name.ends_with(".gradle.kts") || name.ends_with(".gradle") || name.ends_with(".kt"))
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default()
}

fn toml(text: &str) -> toml::Value {
    text.parse().unwrap_or(toml::Value::Boolean(false))
}

pub fn libraries(sources: &Sources<'_>) -> Vec<Library> {
    let mut out = Vec::new();
    let publishes = |words: &[&str]| {
        sources.texts.iter().any(|(p, t)| (p.contains(".github/workflows/") || p.ends_with(".gitlab-ci.yml") || p.ends_with("Makefile")) && words.iter().any(|w| t.contains(w)))
    };
    let readme = sources.texts.iter().find(|(p, _)| p.eq_ignore_ascii_case("readme.md")).map_or("", |(_, t)| t);
    let roots: Vec<String> = sources.texts.iter().filter(|(p, t)| matches!(text::file_name(p), "build.gradle" | "build.gradle.kts") && jvm::subprojects_publish(t)).map(|(p, _)| text::folder(p).to_owned()).collect();
    let conventions = convention_ids(sources);
    let mut paths: Vec<&String> = sources.texts.keys().collect();
    paths.sort();
    for path in paths {
        let written = &sources.texts[path];
        let folder = text::folder(path);
        if text::is_test(path) || shows(folder) {
            continue;
        }
        let beside = |name: &str| {
            let full = if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
            sources.paths.binary_search(&full).is_ok()
        };
        let why = match text::file_name(path) {
            "Cargo.toml" => cargo(&toml(written), beside("src/lib.rs"), readme).or_else(|| crate_for_others(sources, path)),
            "package.json" => npm(&json(written)).filter(|why| why == UNITY || !packed(&json(written), &beside)),
            "pyproject.toml" => {
                python(&toml(written), publishes(&["gh-action-pypi-publish", "twine upload", "uv publish", "poetry publish", "flit publish", "hatch publish", "pdm publish"]), readme)
            }
            "setup.py" => (written.contains("classifiers") || written.contains("url=")).then(|| "setup.py describes a package for others".to_owned()),
            "composer.json" => {
                let value = json(written);
                let kind = value["type"].as_str();
                (value["name"].is_string() && matches!(kind, None | Some("library" | "symfony-bundle" | "composer-plugin" | "wordpress-plugin")) && value["require"]["laravel/framework"].is_null() && !beside("artisan"))
                    .then(|| "composer.json describes a library".to_owned())
            }
            "go.mod" => go(sources, folder).or_else(|| {
                // `https://pkg.go.dev/github.com/a/b`, `go get github.com/a/b`: programs, and packages for others.
                let module = written.lines().find_map(|l| l.strip_prefix("module "))?.trim();
                ["pkg.go.dev/", "godoc.org/", "go get ", "go get -u "].iter().find(|w| readme.contains(&format!("{w}{module}"))).map(|w| format!("the README says `{}` of this module", w.trim()))
            }),
            "build.gradle" | "build.gradle.kts" | "pom.xml" => jvm::published(written).or_else(|| inherited(path, written, &roots, &conventions)).or_else(|| {
                jvm::asked_for(written, readme, sources.paths.binary_search(&"jitpack.yml".to_owned()).is_ok() && folder.is_empty(), sources.paths)
            }),
            // Beside an application, a package cuts it in parts.
            "Package.swift" => (written.contains(".library(") && (folder.is_empty() || !sources.paths.iter().any(|p| p.contains(".xcodeproj/")))).then(|| "Package.swift offers a library".to_owned()),
            name if name.ends_with(".podspec") => Some(format!("{name} describes a pod")),
            name if name.ends_with(".gemspec") => Some(format!("{name} describes a gem")),
            name if name.ends_with(".csproj") => ["<PackageId>", "<GeneratePackageOnBuild>true", "<IsPackable>true"].iter().find(|m| written.contains(**m)).map(|m| format!("{name} says {m}")),
            "Directory.Build.props" => ["<PackageLicenseExpression>", "<PackageProjectUrl>", "<PackageTags>", "<GeneratePackageOnBuild>true", "<IsPackable>true"].iter().find(|m| written.contains(**m)).map(|m| format!("Directory.Build.props says {m}")),
            "CMakeLists.txt" => installs_library(sources, path, written).then(|| "CMakeLists.txt installs a library and its headers".to_owned()),
            "Makefile" => (folder.is_empty() && written.contains("install") && (written.contains(".so") || written.contains(".a:")) && written.contains(".pc")).then(|| "Makefile installs a library".to_owned()),
            _ => None,
        };
        if let Some(why) = why {
            out.push(Library { folder: folder.to_owned(), manifest: path.clone(), why });
        }
    }
    out
}

/// Published through the root build, or through a convention plugin applied here.
fn inherited(path: &str, written: &str, roots: &[String], conventions: &HashSet<String>) -> Option<String> {
    let folder = text::folder(path);
    let mut up = folder.to_owned();
    while !up.is_empty() {
        up = text::folder(&up).to_owned();
        if roots.iter().any(|r| r == &up) {
            return Some("its build publishes it".to_owned());
        }
    }
    if !folder.is_empty() && roots.iter().any(|r| r.is_empty()) {
        return Some("its build publishes it".to_owned());
    }
    jvm::applied(written).iter().any(|n| conventions.contains(n)).then(|| "its build publishes it".to_owned())
}

/// Names of the convention plugins in `buildSrc` or `build-logic` that publish:
/// a script plugin by its file name, a class plugin by its class or by the
/// `id = "…"` that registers it.
fn convention_ids(sources: &Sources<'_>) -> HashSet<String> {
    let known = |p: &str| p.split('/').any(|d| matches!(d, "buildSrc" | "build-logic"));
    fn stem(p: &str) -> &str {
        let name = text::file_name(p);
        name.strip_suffix(".gradle.kts").or_else(|| name.strip_suffix(".gradle")).or_else(|| name.strip_suffix(".kt")).unwrap_or(name)
    }
    let classes: HashSet<String> = sources
        .texts
        .iter()
        .filter(|(p, t)| known(p) && text::file_name(p).ends_with(".kt") && jvm::gradle_publishes(t))
        .map(|(p, _)| stem(p).to_owned())
        .collect();
    let mut out: HashSet<String> = sources
        .texts
        .iter()
        .filter(|(p, t)| known(p) && jvm::gradle_publishes(t))
        .map(|(p, _)| stem(p).to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    for (_, t) in sources.texts.iter().filter(|(p, _)| known(p) && matches!(text::file_name(p), "build.gradle" | "build.gradle.kts")) {
        if !text::words(t).any(|(_, w)| classes.contains(w)) {
            continue;
        }
        for (at, _) in t.match_indices("id =") {
            let rest = t[at + 4..].trim_start();
            if rest.starts_with(['"', '\'']) {
                let quote = rest.chars().next().unwrap_or('"');
                if let Some(end) = rest[1..].find(quote) {
                    out.insert(rest[1..1 + end].to_owned());
                }
            }
        }
    }
    out
}

/// `add_library(name …)` and `install(TARGETS … name …)`, through `set` and `list(APPEND …)` in this file and the ones above it: an unresolved `${…}` counts as installing the libraries of its file.
fn installs_library(sources: &Sources<'_>, path: &str, written: &str) -> bool {
    let defs = cmake_defs(sources, path);
    let made = made_libraries(written, &defs);
    if made.is_empty() {
        return false;
    }
    let (targets, unresolved) = installed_targets(written, &defs);
    unresolved || targets.iter().any(|t| made.iter().any(|(m, _)| m == t))
}

/// This file and the ones above it, root first: `add_subdirectory` reads them before this one.
fn ups(path: &str) -> Vec<String> {
    let folder = text::folder(path);
    let name = text::file_name(path);
    let mut folders: Vec<String> = vec![String::new()];
    if !folder.is_empty() {
        let mut at = String::new();
        for part in folder.split('/') {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            folders.push(at.clone());
        }
    }
    folders
        .into_iter()
        .map(|f| {
            let file = if f == folder { name } else { "CMakeLists.txt" };
            if f.is_empty() { file.to_owned() } else { format!("{f}/{file}") }
        })
        .collect()
}

/// The lists of this file and of the ones above it.
fn cmake_defs(sources: &Sources<'_>, path: &str) -> HashMap<String, Vec<String>> {
    let mut defs: HashMap<String, Vec<String>> = HashMap::new();
    for up in ups(path) {
        let Some(written) = sources.texts.get(&up) else { continue };
        for (var, tokens) in variables(text::file_name(&up), written) {
            defs.entry(var).or_default().extend(tokens);
        }
    }
    defs
}

/// One word of CMake, its `${…}` taken out through the lists.
fn expand(token: &str, defs: &HashMap<String, Vec<String>>, seen: &mut Vec<String>, out: &mut Vec<String>, unresolved: &mut bool) {
    if token.starts_with("$<") {
        return;
    }
    let Some(at) = token.find("${") else {
        out.push(token.to_owned());
        return;
    };
    let Some(close) = token[at + 2..].find('}') else {
        *unresolved = true;
        return;
    };
    let var = &token[at + 2..at + 2 + close];
    if var.is_empty() || seen.iter().any(|s| s == var) {
        *unresolved = true;
        return;
    }
    let Some(values) = defs.get(var) else {
        *unresolved = true;
        return;
    };
    seen.push(var.to_owned());
    for value in values {
        let joined = format!("{}{}{}", &token[..at], value, &token[at + 2 + close + 1..]);
        expand(&joined, defs, seen, out, unresolved);
    }
    seen.pop();
}

fn expanded(token: &str, defs: &HashMap<String, Vec<String>>) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut unresolved = false;
    expand(token, defs, &mut Vec::new(), &mut out, &mut unresolved);
    (out, unresolved)
}

/// The words inside each `install(…)` of a file.
fn installs(written: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for (at, _) in written.match_indices("install(") {
        let before = at.checked_sub(1).and_then(|i| written.as_bytes().get(i).copied());
        if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        if let Some(inner) = inside_parens(written, at + 7) {
            out.push(split_tokens(inner));
        }
    }
    out
}

/// The libraries a file makes, by their name, with what they are made of.
fn made_libraries(written: &str, defs: &HashMap<String, Vec<String>>) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (at, _) in written.match_indices("add_library(") {
        let before = at.checked_sub(1).and_then(|i| written.as_bytes().get(i).copied());
        if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        let Some(inner) = inside_parens(written, at + 11) else { continue };
        let tokens = split_tokens(inner);
        let Some(first) = tokens.first() else { continue };
        let (mut names, _) = expanded(first, defs);
        if names.is_empty() {
            names.push(first.clone());
        }
        let mut made: Vec<String> = Vec::new();
        for token in tokens.iter().skip(1) {
            if matches!(token.as_str(), "STATIC" | "SHARED" | "MODULE" | "OBJECT" | "INTERFACE" | "IMPORTED" | "ALIAS" | "UNKNOWN" | "GLOBAL" | "EXCLUDE_FROM_ALL" | "SYSTEM" | "WIN32" | "MACOSX_BUNDLE") {
                continue;
            }
            let (got, _) = expanded(token, defs);
            made.extend(got);
        }
        for name in names {
            out.push((name, made.clone()));
        }
    }
    out
}

/// What `install(TARGETS …)` installs, and whether a name could not be read.
fn installed_targets(written: &str, defs: &HashMap<String, Vec<String>>) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut unresolved = false;
    for tokens in installs(written) {
        if tokens.first().map_or(true, |t| t.as_str() != "TARGETS") {
            continue;
        }
        for token in tokens.iter().skip(1) {
            if matches!(token.as_str(), "ARCHIVE" | "LIBRARY" | "RUNTIME" | "FRAMEWORK" | "BUNDLE" | "OBJECTS" | "INCLUDES" | "PUBLIC_HEADER" | "PRIVATE_HEADER" | "RESOURCE" | "DESTINATION" | "EXPORT" | "CONFIGURATIONS" | "COMPONENT" | "NAMELINK_COMPONENT" | "OPTIONAL" | "EXCLUDE_FROM_ALL" | "USE_SOURCE_PERMISSIONS" | "PERMISSIONS" | "FILE_SET") {
                break;
            }
            expand(token, defs, &mut Vec::new(), &mut out, &mut unresolved);
        }
    }
    (out, unresolved)
}

fn join_path(base: &str, rest: &str) -> String {
    let rest = rest.trim_start_matches("./").trim_start_matches('/').trim_end_matches('/');
    if base.is_empty() {
        rest.to_owned()
    } else if rest.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{rest}")
    }
}

fn is_header(path: &str) -> bool {
    matches!(path.rsplit('.').next(), Some("h" | "hpp" | "hh" | "inl"))
}

fn under_path(path: &str, base: &str) -> bool {
    let base = base.trim_matches('/');
    base.is_empty() || path == base || path.strip_prefix(base).is_some_and(|r| r.starts_with('/'))
}

fn pattern_matches(name: &str, pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(ext) = pattern.strip_prefix("*.") {
        return name.rsplit('.').next() == Some(ext);
    }
    if let Some(suffix) = pattern.strip_prefix('*') {
        return name.ends_with(suffix);
    }
    name == pattern || name.ends_with(&format!("/{pattern}"))
}

/// crates.io refuses a crate without a licence or a description.
fn cargo(value: &toml::Value, lib: bool, readme: &str) -> Option<String> {
    let package = value.get("package")?;
    // `ibx = { git = "…" }`, `cargo add ibx`: how to take it from another project.
    if let Some(name) = package.get("name").and_then(toml::Value::as_str).filter(|_| lib || value.get("lib").is_some()) {
        let asks = |line: &str| {
            let line = line.trim().trim_start_matches("$ ");
            line.strip_prefix(name).is_some_and(|r| r.trim_start().strip_prefix('=').is_some_and(|r| r.trim_start().starts_with(['"', '{']))) || line.strip_prefix("cargo add ").is_some_and(|r| r.split_whitespace().any(|w| w == name))
        };
        if readme.lines().any(asks) {
            return Some(format!("the README says how to depend on {name}"));
        }
    }
    let has = |key: &str| package.get(key).is_some();
    let refused = package.get("publish").is_some_and(|p| p.as_bool() == Some(false) || p.as_array().is_some_and(Vec::is_empty));
    let offered = (lib || value.get("lib").is_some()) && !refused && has("description") && (has("license") || has("license-file"));
    offered.then(|| "Cargo.toml has a library, a licence and a description, and does not refuse to be published".to_owned())
}

/// A crate with a library and no program of its own, that no program here is made with: somebody else takes it.
fn crate_for_others(sources: &Sources<'_>, path: &str) -> Option<String> {
    let helps = |p: &str| p.split('/').any(|f| matches!(f, "xtask" | "fuzz" | "examples" | "example" | "benches" | "tests" | "fixtures" | "templates"));
    let holds = |path: &str, value: &toml::Value| {
        let folder = text::folder(path);
        let main = |p: &String| p.strip_prefix(folder).map(|r| r.trim_start_matches('/')).is_some_and(|r| r == "src/main.rs" || r.starts_with("src/bin/") && r.ends_with(".rs"));
        value.get("bin").is_some() || sources.paths.iter().any(main)
    };
    let value = toml(&sources.texts[path]);
    let (package, lib) = (value.get("package")?, value.get("lib"));
    let name = package.get("name")?.as_str()?;
    let source = if text::folder(path).is_empty() { "src/lib.rs".to_owned() } else { format!("{}/src/lib.rs", text::folder(path)) };
    let refused = package.get("publish").is_some_and(|p| p.as_bool() == Some(false) || p.as_array().is_some_and(Vec::is_empty));
    // What another language loads offers what its marks say, not its public names.
    let loaded = lib.and_then(|l| l.get("crate-type").or(l.get("crate_type"))).is_some_and(|t| t.to_string().contains("cdylib") || t.to_string().contains("staticlib"));
    if lib.is_none() && sources.paths.binary_search(&source).is_err() || refused || loaded || holds(path, &value) {
        return None;
    }
    let others: Vec<(&str, toml::Value)> = sources.texts.iter().filter(|(p, _)| p.as_str() != path && text::file_name(p) == "Cargo.toml" && !helps(p)).map(|(p, t)| (p.as_str(), toml(t))).collect();
    let program = others.iter().any(|(p, v)| v.get("package").is_some() && holds(p, v));
    let taken = others.iter().any(|(_, v)| depends(v, name));
    (!program || !taken).then(|| format!("{name} is a library, and no program here is made with it"))
}

/// `[dependencies]` for all systems or for one, under its name or another.
fn depends(value: &toml::Value, name: &str) -> bool {
    let within = |v: &toml::Value| ["dependencies", "build-dependencies"].iter().filter_map(|k| v.get(k)?.as_table()).any(|t| t.iter().any(|(key, spec)| spec.get("package").and_then(toml::Value::as_str).unwrap_or(key) == name));
    within(value) || value.get("target").and_then(toml::Value::as_table).is_some_and(|t| t.values().any(within))
}

/// An application of a desk, of an editor or of a telephone: people run it, and import nothing of it.
pub fn packed(value: &serde_json::Value, beside: &impl Fn(&str) -> bool) -> bool {
    let needs = |name: &str| ["dependencies", "devDependencies"].iter().any(|k| !value[*k][name].is_null());
    let builder = ["yml", "yaml", "json", "json5", "toml", "js", "cjs", "mjs", "ts"].iter().any(|e| beside(&format!("electron-builder.{e}")) || beside(&format!("electron-builder.config.{e}")) || beside(&format!("forge.config.{e}")));
    let editor = value["engines"]["vscode"].is_string() && value["contributes"].is_object();
    let start = value["main"].as_str().unwrap_or("");
    let expo = start.starts_with("expo-router/") || start.starts_with("expo/") || start.starts_with("node_modules/");
    // A library made for Electron needs it for its tests, and says which files it gives.
    let offers = ["exports", "types", "typings", "module", "files", "publishConfig"].iter().any(|k| !value[*k].is_null());
    let electron = !offers && ["electron", "electron-nightly", "electron-builder", "electron-packager", "@electron/packager", "@electron-forge/cli"].iter().any(|n| needs(n));
    builder || !value["build"]["appId"].is_null() || !value["config"]["forge"].is_null() || editor || expo || electron
}

/// A folder of examples: what it holds is there to be read.
pub fn shows(folder: &str) -> bool {
    folder.split('/').any(|f| matches!(f, "examples" | "example" | "fixtures" | "samples" | "demo" | "templates"))
}

/// A command and nothing to import: `bin`, and no entry for the code of others.
pub fn program(value: &serde_json::Value) -> bool {
    !value["bin"].is_null() && ["main", "module", "types", "typings", "exports"].iter().all(|k| value[*k].is_null())
}

fn npm(value: &serde_json::Value) -> Option<String> {
    if value["unity"].is_string() && value["name"].is_string() {
        return Some(UNITY.to_owned());
    }
    if !value["name"].is_string() || value["private"].as_bool() == Some(true) || value["version"].is_null() || program(value) {
        return None;
    }
    let entry = ["exports", "types", "typings", "module", "main", "publishConfig"].iter().find(|k| !value[**k].is_null())?;
    // `npm init` writes `main` in every application.
    if *entry == "main" && value["files"].is_null() && value["repository"].is_null() && value["publishConfig"].is_null() {
        return None;
    }
    Some(format!("package.json is not private and has \"{entry}\""))
}

fn python(value: &toml::Value, publishes: bool, readme: &str) -> Option<String> {
    let poetry = value.get("tool").and_then(|t| t.get("poetry"));
    if poetry.and_then(|p| p.get("package-mode")).and_then(toml::Value::as_bool) == Some(false) {
        return None;
    }
    let project = value.get("project").or(poetry)?;
    let name = project.get("name")?.as_str()?;
    if publishes {
        return Some(format!("{name} is published by the project's own scripts"));
    }
    if project.get("classifiers").is_some_and(|c| c.to_string().contains("::")) {
        return Some(format!("pyproject.toml classifies {name} for the package index"));
    }
    ["pip install ", "uv add ", "poetry add ", "uv pip install "].iter().find(|c| {
        readme.match_indices(**c).any(|(at, _)| {
            let rest = readme[at + c.len()..].trim_start_matches(['"', '\'']);
            rest.len() >= name.len() && rest.is_char_boundary(name.len()) && rest[..name.len()].eq_ignore_ascii_case(name)
        })
    }).map(|c| format!("the README says `{c}{name}`"))
}

/// A module without a program is there to be imported; one with a program is an
/// application, whatever its other folders could offer.
fn go(sources: &Sources<'_>, folder: &str) -> Option<String> {
    let under = |p: &str| folder.is_empty() || p.strip_prefix(folder).is_some_and(|r| r.starts_with('/'));
    let program = sources.paths.iter().any(|p| under(p) && (text::file_name(p) == "main.go" || p.contains("/cmd/") || p.starts_with("cmd/")) && p.ends_with(".go") && !p.contains("example"));
    // `caddy.go` beside `cmd/caddy/main.go`: programs and a package at the root, which others import.
    let root = sources.paths.iter().filter(|p| text::folder(p) == folder && p.ends_with(".go") && !p.ends_with("_test.go")).collect::<Vec<_>>();
    let package = !root.is_empty() && root.iter().all(|p| text::file_name(p) != "main.go");
    match (program, package) {
        (false, _) => Some("go.mod without any program: a module to import".to_owned()),
        (true, true) => Some("go.mod with a package at its root, beside its programs".to_owned()),
        _ => None,
    }
}

/// Is this declaration offered by one of the libraries?
/// Headers that the build of a library in C puts on the machine for others.
pub fn installed<'a>(path: &str, written: &str, sources: &Sources<'a>) -> Vec<&'a String> {
    let name = text::file_name(path);
    if !(matches!(name, "CMakeLists.txt" | "meson.build" | "configure.ac") || name.starts_with("Makefile") || name.ends_with(".cmake") || name.ends_with(".mk")) {
        return Vec::new();
    }
    let paths = sources.paths;
    let folder = text::folder(path);
    let defs = variables(name, written);
    let bare = name == "meson.build";
    let mut named: Vec<String> = Vec::new();
    for mark in ["include_HEADERS", "install_headers(", "PUBLIC_HEADER", "pkginc", "install(FILES", "INSTALL_HEADERS"] {
        for (at, _) in written.match_indices(mark) {
            // What is given: a line gone on with `\` for Automake, to the
            // closing bracket for the calls of CMake and Meson.
            let rest = &written[at + mark.len()..];
            let given: &str = if mark == "include_HEADERS" {
                let mut end = rest.len();
                let mut from = 0;
                loop {
                    match rest[from..].find('\n') {
                        Some(n) => {
                            let line_end = from + n;
                            if rest[..line_end].trim_end().ends_with('\\') {
                                from = line_end + 1;
                                continue;
                            }
                            end = line_end;
                            break;
                        }
                        None => break,
                    }
                }
                &rest[..end]
            } else if matches!(mark, "pkginc" | "INSTALL_HEADERS") {
                rest.split('\n').next().unwrap_or("")
            } else {
                rest.split(')').next().unwrap_or("")
            };
            let mut seen: Vec<String> = Vec::new();
            for (_, list) in text::words(given) {
                if defs.contains_key(list) {
                    resolve(list, &defs, &mut named, &mut seen, bare);
                }
            }
            let mut depth = 0i32;
            for line in written[at..].lines().take(200) {
                depth += line.matches('(').count() as i32 - line.matches(')').count() as i32;
                named.extend(line.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | ',' | '(' | ')' | '[' | ']')).filter(|w| [".h", ".hpp", ".hh"].iter().any(|e| w.ends_with(e))).map(str::to_owned));
                if depth <= 0 && !line.trim_end().ends_with('\\') {
                    break;
                }
            }
        }
    }
    // `include/lib/part.h`, and the build puts headers somewhere.
    let puts = ["install(", "install_", "HEADERS", "export(", "$(PREFIX)", "$(DESTDIR)"].iter().any(|w| written.contains(w));
    let public = |path: &str| puts && text::folder(path).split('/').any(|d| d == "include") && !text::is_test(path);
    let ends = |path: &str, word: &str| {
        let word = word.rsplit(['}', '*']).next().unwrap_or(word).trim_start_matches(['.', '/']);
        path == word || path.strip_suffix(word).is_some_and(|p| p.ends_with('/')) || word == "h" || word == "hpp"
    };
    // An installed library keeps the headers its `install(FILES|DIRECTORY …)` names, or, when that cannot be read, all the headers of its targets' folders.
    let mut extra: Vec<&'a String> = Vec::new();
    if name == "CMakeLists.txt" || name.ends_with(".cmake") {
        let ups = ups(path);
        let mut folders: Vec<String> = Vec::new();
        let mut installed_library = false;
        for up in &ups {
            let Some(text) = sources.texts.get(up) else { continue };
            let defs = cmake_defs(sources, up);
            let made = made_libraries(text, &defs);
            let (targets, unresolved) = installed_targets(text, &defs);
            for (target, sources_of) in &made {
                if !unresolved && !targets.contains(target) {
                    continue;
                }
                installed_library = true;
                let base = text::folder(up);
                if sources_of.is_empty() {
                    folders.push(base.to_owned());
                }
                for source in sources_of {
                    folders.push(join_path(base, text::folder(source)));
                }
            }
        }
        if installed_library {
            let mut read_any = !named.is_empty();
            let mut dirs: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
            for up in &ups {
                let Some(text) = sources.texts.get(up) else { continue };
                let defs = cmake_defs(sources, up);
                let base = text::folder(up);
                for tokens in installs(text) {
                    match tokens.first().map_or("", |t| t.as_str()) {
                        "FILES" => {
                            for token in tokens.iter().skip(1) {
                                if token.as_str() == "DESTINATION" {
                                    break;
                                }
                                let (got, _) = expanded(token, &defs);
                                for word in got {
                                    if is_header(&word) {
                                        named.push(word);
                                        read_any = true;
                                    }
                                }
                            }
                        }
                        "DIRECTORY" => {
                            let end = tokens.iter().position(|t| t.as_str() == "DESTINATION").unwrap_or(tokens.len());
                            let mut patterns: Vec<String> = Vec::new();
                            let mut excludes: Vec<String> = Vec::new();
                            for i in end..tokens.len() {
                                if tokens[i].as_str() != "PATTERN" {
                                    continue;
                                }
                                let Some(pattern) = tokens.get(i + 1) else { continue };
                                if tokens.get(i + 2).is_some_and(|t| t.as_str() == "EXCLUDE") {
                                    excludes.push(pattern.clone());
                                } else {
                                    patterns.push(pattern.clone());
                                }
                            }
                            for token in &tokens[1..end] {
                                let token = token.replace("${CMAKE_CURRENT_SOURCE_DIR}", base).replace("${CMAKE_SOURCE_DIR}", "");
                                let (got, unresolved) = expanded(&token, &defs);
                                if unresolved && got.is_empty() {
                                    continue;
                                }
                                for dir in got {
                                    if is_header(&dir) {
                                        named.push(dir);
                                        read_any = true;
                                    } else {
                                        dirs.push((join_path(base, &dir), patterns.clone(), excludes.clone()));
                                        read_any = true;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            for p in paths.iter().filter(|p| is_header(p)) {
                let file = text::file_name(p);
                if dirs.iter().any(|(base, patterns, excludes)| under_path(p, base) && (patterns.is_empty() || patterns.iter().any(|pat| pattern_matches(file, pat))) && !excludes.iter().any(|pat| pattern_matches(file, pat))) {
                    extra.push(p);
                }
            }
            if !read_any {
                for p in paths.iter().filter(|p| is_header(p)) {
                    if folders.iter().any(|f| under_path(p, f)) {
                        extra.push(p);
                    }
                }
            }
        }
    }
    let mut found: Vec<&'a String> = paths.iter().filter(|p| std::path::Path::new(p).starts_with(folder) && matches!(p.rsplit('.').next(), Some("h" | "hpp" | "hh" | "inl")) && (public(p) || named.iter().any(|w| ends(p, w)))).collect();
    for p in extra {
        if !found.contains(&p) {
            found.push(p);
        }
    }
    found
}

/// The lists a build file makes, by the name of the list: what it holds,
/// lines gone on with `\` included.
fn variables(name: &str, written: &str) -> HashMap<String, Vec<String>> {
    let mut defs: HashMap<String, Vec<String>> = HashMap::new();
    if name.starts_with("Makefile") || name.ends_with(".mk") {
        let mut logical = String::new();
        let flush = |line: &str, defs: &mut HashMap<String, Vec<String>>| {
            let line = line.split('#').next().unwrap_or("");
            let Some(eq) = line.find('=') else { return };
            let raw = line[..eq].trim();
            let var = raw.trim_end_matches(['+', ':', '?', '!', ';']).trim();
            if var.is_empty() || !var.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) {
                return;
            }
            let tokens = line[eq + 1..].split_whitespace().map(|w| w.trim_matches(['\'', '"', ',', ';']).to_owned()).filter(|w| !w.is_empty()).collect();
            put(defs, var, raw.ends_with('+'), tokens);
        };
        for line in written.lines() {
            let continued = line.trim_end().ends_with('\\');
            logical.push_str(line.trim_end().strip_suffix('\\').unwrap_or(line.trim_end()));
            logical.push(' ');
            if !continued {
                flush(&logical, &mut defs);
                logical.clear();
            }
        }
        if !logical.trim().is_empty() {
            flush(&logical, &mut defs);
        }
    }
    if name == "meson.build" {
        let mut lines = written.lines();
        while let Some(line) = lines.next() {
            let t = line.trim_start();
            let end = t.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(t.len());
            if end == 0 {
                continue;
            }
            let var = &t[..end];
            let rest = t[end..].trim_start();
            let (append, mut value) = if let Some(r) = rest.strip_prefix("+=") {
                (true, r.to_owned())
            } else if rest.starts_with('=') && !rest.starts_with("==") {
                (false, rest[1..].to_owned())
            } else {
                continue;
            };
            let lead = value.trim_start().to_owned();
            let tokens = if lead.starts_with('[') {
                while !value.contains(']') {
                    match lines.next() {
                        Some(more) => {
                            value.push(' ');
                            value.push_str(more);
                        }
                        None => break,
                    }
                }
                let inner = value.split('[').nth(1).unwrap_or("");
                split_tokens(inner.split(']').next().unwrap_or(inner))
            } else if let Some(at) = value.find("files(") {
                loop {
                    let mut depth = 0i32;
                    for b in value[at..].bytes() {
                        match b {
                            b'(' => depth += 1,
                            b')' => depth -= 1,
                            _ => {}
                        }
                    }
                    if depth <= 0 {
                        break;
                    }
                    match lines.next() {
                        Some(more) => {
                            value.push(' ');
                            value.push_str(more);
                        }
                        None => break,
                    }
                }
                let inner = &value[at + 6..];
                split_tokens(inner.split(')').next().unwrap_or(inner))
            } else {
                split_tokens(&value)
            };
            put(&mut defs, var, append, tokens);
        }
    }
    if name == "CMakeLists.txt" || name.ends_with(".cmake") {
        for mark in ["set(", "list("] {
            for (at, _) in written.match_indices(mark) {
                let before = at.checked_sub(1).and_then(|i| written.as_bytes().get(i).copied());
                if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    continue;
                }
                let Some(inner) = inside_parens(written, at + mark.len() - 1) else { continue };
                let mut parts = split_tokens(inner).into_iter();
                let Some(first) = parts.next() else { continue };
                if mark == "set(" {
                    let mut tokens = Vec::new();
                    for tok in parts {
                        if tok == "CACHE" {
                            break;
                        }
                        tokens.push(tok);
                    }
                    put(&mut defs, &first, false, tokens);
                } else if matches!(first.as_str(), "APPEND" | "PREPEND") {
                    // `list(APPEND var items...)`: the subcommand comes first.
                    if let Some(var) = parts.next() {
                        put(&mut defs, &var, true, parts.collect());
                    }
                } else if first == "INSERT" {
                    let var = parts.next();
                    let _ = parts.next();
                    if let Some(var) = var {
                        put(&mut defs, &var, true, parts.collect());
                    }
                }
            }
        }
    }
    defs
}

fn put(defs: &mut HashMap<String, Vec<String>>, var: &str, append: bool, tokens: Vec<String>) {
    if append {
        defs.entry(var.to_owned()).or_default().extend(tokens);
    } else {
        defs.insert(var.to_owned(), tokens);
    }
}

fn split_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | ',' | ';'))
        .filter(|w| !w.is_empty())
        .map(|w| w.trim_matches(['\'', '"', ',', ';', '[', ']', '(', ')']).to_owned())
        .filter(|w| !w.is_empty())
        .collect()
}

fn inside_parens(written: &str, open: usize) -> Option<&str> {
    let bytes = written.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&written[open + 1..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The headers a list holds, through the lists it names itself.
fn resolve(name: &str, defs: &HashMap<String, Vec<String>>, named: &mut Vec<String>, seen: &mut Vec<String>, bare: bool) {
    if seen.iter().any(|s| s == name) {
        return;
    }
    seen.push(name.to_owned());
    let Some(tokens) = defs.get(name) else { return };
    for token in tokens {
        let token = token.as_str();
        let mut referenced = false;
        let mut i = 0;
        while i < token.len() {
            let Some(at) = token[i..].find('$') else { break };
            let at = i + at;
            if !token[at + 1..].starts_with(['(', '{']) {
                i = at + 1;
                continue;
            }
            let inner = &token[at + 2..];
            let mut end = 0;
            for (j, c) in inner.char_indices() {
                if c.is_alphanumeric() || c == '_' {
                    end = j + c.len_utf8();
                } else {
                    break;
                }
            }
            if end == 0 {
                i = at + 2;
                continue;
            }
            referenced = true;
            let refer = &inner[..end];
            if defs.contains_key(refer) {
                resolve(refer, defs, named, seen, bare);
            }
            i = at + 2 + end;
        }
        if [".h", ".hpp", ".hh", ".inl"].iter().any(|e| token.ends_with(e)) {
            named.push(token.to_owned());
        } else if bare && !referenced && defs.contains_key(token) && token.chars().all(|c| c.is_alphanumeric() || c == '_') {
            resolve(token, defs, named, seen, bare);
        }
    }
}

pub fn offered(libraries: &[Library], path: &str, decl: &Decl, owner_public: bool) -> bool {
    if !decl.public || decl.internal || !owner_public || decl.test || matches!(decl.reach, Reach::Around | Reach::File | Reach::Folder) {
        return false;
    }
    // Seen from the package: `tools/dap/src/lib.rs` is the root of the crate `tools/dap`, and `src/tools/` a module of it.
    let closed = |within: &str| within.split('/').any(|p| matches!(p, "internal" | "_internal" | "bin")) || matches!(within.split('/').next(), Some("scripts" | "tools" | "bench" | "benchmarks" | "examples" | "example" | "docs"));
    if text::file_name(path) == "main.rs" || text::file_name(path) == "build.rs" {
        return false;
    }
    let inside = libraries.iter().filter(|l| l.folder.is_empty() || path.strip_prefix(l.folder.as_str()).is_some_and(|r| r.starts_with('/'))).filter(|l| !closed(path[l.folder.len()..].trim_start_matches('/')));
    inside.into_iter().any(|l| {
        let same = match text::file_name(&l.manifest) {
            "Cargo.toml" => path.ends_with(".rs"),
            "package.json" if l.why == UNITY => path.ends_with(".cs"),
            "package.json" => matches!(path.rsplit('.').next(), Some("js" | "ts" | "mjs" | "cjs" | "jsx" | "tsx" | "mts" | "cts")),
            "pyproject.toml" | "setup.py" => path.ends_with(".py"),
            "composer.json" => path.ends_with(".php"),
            "go.mod" => path.ends_with(".go"),
            "CMakeLists.txt" | "Makefile" => matches!(path.rsplit('.').next(), Some("c" | "h" | "cc" | "cpp" | "hpp" | "hh")),
            "build.gradle" | "build.gradle.kts" | "pom.xml" => path.ends_with(".java") || path.ends_with(".kt"),
            "Package.swift" => path.ends_with(".swift"),
            name if name.ends_with(".podspec") => path.ends_with(".swift"),
            name if name.ends_with(".gemspec") => path.ends_with(".rb"),
            _ => path.ends_with(".cs"),
        };
        same
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(files: &[(&str, &str)]) -> Vec<String> {
        let mut paths: Vec<String> = files.iter().map(|f| f.0.to_owned()).collect();
        paths.sort();
        let texts = files.iter().map(|f| (f.0.to_owned(), f.1.to_owned())).collect();
        libraries(&Sources { paths: &paths, texts: &texts }).into_iter().map(|l| l.manifest).collect()
    }

    #[test]
    fn an_application_offers_nothing() {
        assert!(decide(&[("package.json", r#"{"name":"a","version":"1.0.0","private":true,"main":"x.js"}"#)]).is_empty());
        assert!(decide(&[("package.json", r#"{"name":"a","version":"1.0.0","main":"index.js"}"#)]).is_empty());
        // A command that is published; with an entry, it is a library too.
        assert!(decide(&[("package.json", r#"{"name":"a","version":"1.0.0","bin":"a.js","publishConfig":{"access":"public"}}"#)]).is_empty());
        assert_eq!(decide(&[("package.json", r#"{"name":"a","version":"1.0.0","bin":"a.js","main":"a.js","publishConfig":{"access":"public"}}"#)]).len(), 1);
        assert!(decide(&[("pyproject.toml", "[project]\nname='a'\nversion='1'\n")]).is_empty());
        assert!(decide(&[("Cargo.toml", "[package]\nname='a'\n"), ("src/lib.rs", ""), ("src/main.rs", "")]).is_empty());
        assert!(decide(&[("go.mod", "module a"), ("main.go", "")]).is_empty());
        assert!(decide(&[("composer.json", r#"{"name":"a/b","type":"project"}"#)]).is_empty());
    }

    #[test]
    fn a_crate_that_no_program_here_takes_is_for_others() {
        let cargo = |more: &str| format!("[package]\nname='a'\n{more}");
        let lib = |more: &str| decide(&[("Cargo.toml", &cargo(more)), ("src/lib.rs", "")]).len();
        assert_eq!((lib(""), lib("[lib]\npath='a.rs'\n"), lib("publish=false\n"), lib("[lib]\ncrate-type=['cdylib']\n"), lib("[[bin]]\nname='b'\npath='b.rs'\n")), (1, 1, 0, 0, 0));
        assert!(decide(&[("Cargo.toml", &cargo("")), ("src/lib.rs", ""), ("src/bin/run.rs", "")]).is_empty());
        // In a workspace: `core` is a part of the program, `sdk` is taken by nobody here.
        let member = |name: &str, more: &str| format!("[package]\nname='{name}'\n{more}");
        let files = |app: &str| decide(&[("app/Cargo.toml", app), ("app/src/main.rs", ""), ("core/Cargo.toml", &member("core", "")), ("core/src/lib.rs", ""), ("sdk/Cargo.toml", &member("sdk", "[dependencies]\ncore={path='../core'}\n")), ("sdk/src/lib.rs", "")]);
        assert_eq!(files(&member("app", "[dependencies]\ncore={path='../core'}\n")), ["sdk/Cargo.toml"]);
        assert_eq!(files(&member("app", "[target.'cfg(unix)'.dependencies]\nkit={package='core',path='../core'}\n")), ["sdk/Cargo.toml"]);
        // Only helpers run here.
        let help = decide(&[("Cargo.toml", &member("a", "")), ("src/lib.rs", ""), ("xtask/Cargo.toml", &member("xtask", "[dependencies]\na={path='..'}\n")), ("xtask/src/main.rs", "")]);
        assert_eq!(help, ["Cargo.toml"]);
    }

    #[test]
    fn an_application_with_a_repository_is_no_library() {
        let app = |more: &str| format!("{{\"name\":\"a\",\"version\":\"1.0.0\",\"repository\":\"x/y\",\"main\":\"./out/main.js\"{more}}}");
        let one = |more: &str| decide(&[("package.json", &app(more))]).len();
        assert_eq!((one(""), one(r#","devDependencies":{"electron":"^30"}"#), one(r#","build":{"appId":"x.y"}"#), one(r#","engines":{"vscode":"^1"},"contributes":{}"#)), (1, 0, 0, 0));
        assert!(decide(&[("package.json", &app("")), ("electron-builder.yml", "")]).is_empty());
        assert!(decide(&[("package.json", &app("").replace("./out/main.js", "expo-router/entry"))]).is_empty());
        // Made for the applications of others.
        assert_eq!((one(r#","devDependencies":{"electron":"^30"},"files":["index.js"]"#), one(r#","devDependencies":{"electron":"^30"},"exports":"./index.js""#)), (1, 1));
    }

    #[test]
    fn a_library_says_so() {
        assert_eq!(decide(&[("package.json", r#"{"name":"a","version":"1.0.0","exports":"./x.js"}"#)]).len(), 1);
        assert_eq!(decide(&[("pyproject.toml", "[project]\nname='a'\n"), ("README.md", "Run `pip install a`.")]).len(), 1);
        assert_eq!(decide(&[("pyproject.toml", "[project]\nname='a'\n"), (".github/workflows/r.yml", "uses: pypa/gh-action-pypi-publish@v1")]).len(), 1);
        assert_eq!(decide(&[("a/Cargo.toml", "[package]\nname='a'\ndescription='d'\nlicense='MIT'\n"), ("a/src/lib.rs", "")]), ["a/Cargo.toml"]);
        assert_eq!(decide(&[("Cargo.toml", "[package]\nname='a'\n"), ("README.md", "```toml\na = { git = \"https://b\" }\n```\n"), ("src/lib.rs", "")]).len(), 1);
        assert_eq!(decide(&[("go.mod", "module a"), ("a.go", "")]).len(), 1);
        assert_eq!(decide(&[("a.gemspec", "")]).len(), 1);
    }

    #[test]
    fn a_module_published_through_its_root_or_a_convention_plugin() {
        let root = "subprojects {\n    apply(plugin = \"maven-publish\")\n}\n";
        assert_eq!(decide(&[("build.gradle.kts", root), ("core/build.gradle.kts", "")]), ["build.gradle.kts", "core/build.gradle.kts"]);
        assert!(decide(&[("core/build.gradle.kts", "")]).is_empty());
        let plugin = "plugins {\n    `maven-publish`\n}\n";
        assert_eq!(decide(&[("buildSrc/src/main/kotlin/publishing.gradle.kts", plugin), ("core/build.gradle.kts", "plugins {\n    id(\"publishing\")\n}\n")]), ["core/build.gradle.kts"]);
    }
}
