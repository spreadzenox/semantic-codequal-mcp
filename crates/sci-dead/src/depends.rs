//! Dependencies that manifests ask for, and the words that would show their use.
use crate::text;
use crate::{cargo, go};
use memchr::memmem::Finder;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Npm,
    Python,
    Cargo,
    Go,
    Php,
    Ruby,
    CSharp,
}

#[derive(Clone, Debug)]
pub struct Need {
    pub manifest: String,
    pub line: u32,
    pub name: String,
    pub kind: Kind,
    /// Any of these, as a whole word, in any file under the manifest.
    pub keys: Vec<String>,
    /// Asked for by builds and checks only.
    pub dev: bool,
    /// Names of its `bin`, from a lock or its own package.json: one
    /// of them in a script, a shell file or a string is a use.
    pub bin: Vec<String>,
    /// It has a `bin` of its own (pnpm: `hasBin: true`), whose name
    /// no lock gives.
    pub bin_unknown: bool,
}

fn line_of(text: &str, find: impl Fn(&str) -> bool) -> u32 {
    text.lines().position(find).map_or(1, |n| n as u32 + 1)
}

/// `beside`: text of another file of the same folder, a lock most often.
pub fn needs(path: &str, written: &str, beside: impl Fn(&str) -> Option<String>) -> Vec<Need> {
    let name = text::file_name(path);
    let mut out = Vec::new();
    let mut add = |name: &str, line: u32, kind: Kind, keys: Vec<String>, dev: bool, bin: Vec<String>, bin_unknown: bool| {
        out.push(Need { manifest: path.to_owned(), line, name: name.to_owned(), kind, keys, dev, bin, bin_unknown });
    };
    match name {
        "Cargo.toml" => {
            for dep in cargo::requirements(written) {
                let mut keys = dep.keys;
                // `[lib] name` of a crate in the repository: `use bar::…` for `foo-bar`.
                if let Some(at) = &dep.path {
                    let mut parts: Vec<&str> = text::folder(path).split('/').filter(|p| !p.is_empty()).collect();
                    for part in at.split('/').filter(|p| !p.is_empty() && *p != ".") {
                        if part == ".." {
                            parts.pop();
                        } else {
                            parts.push(part);
                        }
                    }
                    let mut inside = parts.join("/");
                    if !inside.ends_with(".toml") {
                        inside = if inside.is_empty() { "Cargo.toml".to_owned() } else { format!("{inside}/Cargo.toml") };
                    }
                    if let Some(crate_text) = beside(&inside) {
                        let crate_text = crate_text.parse::<toml::Value>().unwrap_or(toml::Value::Boolean(false));
                        if let Some(lib) = crate_text.get("lib").and_then(|v| v.get("name")).and_then(toml::Value::as_str) {
                            if !keys.contains(&lib.to_owned()) {
                                keys.push(lib.to_owned());
                            }
                        }
                    }
                }
                add(&dep.name, dep.line, Kind::Cargo, keys, dep.dev, Vec::new(), false);
            }
        }
        "go.mod" => {
            for dep in go::requirements(written) {
                add(&dep.name, dep.line, Kind::Go, vec![dep.name.clone()], false, Vec::new(), false);
            }
        }
        "package.json" => {
            let value: serde_json::Value = serde_json::from_str(written.trim_start_matches('\u{feff}')).unwrap_or_default();
            // What a library asks its users for is not its own use.
            let asked: HashSet<String> = ["package-lock.json", "pnpm-lock.yaml", "bun.lock"].iter().filter_map(|l| beside(l)).flat_map(|t| peers(&t)).collect();
            let all: Vec<&String> = ["dependencies", "devDependencies"].iter().flat_map(|t| value[*t].as_object().into_iter().flatten()).map(|(n, _)| n).collect();
            // `jest-environment-jsdom` is looked for by `jest`.
            let adds = |name: &str| all.iter().any(|o| o.len() > 3 && !matches!(o.as_str(), "react" | "next" | "node" | "redux" | "express" | "fastify" | "lodash" | "date") && name.strip_prefix(o.as_str()).is_some_and(|r| r.starts_with('-')));
            // Each lock is read once for all of them.
            let locks: Vec<serde_json::Value> = ["package-lock.json", "npm-shrinkwrap.json"].iter().filter_map(|l| beside(l)).filter_map(|t| serde_json::from_str(&t).ok()).collect();
            let (pnpm, yarn) = (beside("pnpm-lock.yaml"), beside("yarn.lock").is_some());
            for table in ["dependencies", "devDependencies"] {
                for (name, _) in value[table].as_object().into_iter().flatten() {
                    if npm_silent(name) || asked.contains(name) || adds(name) || value["peerDependencies"].get(name).is_some() {
                        continue;
                    }
                    let line = line_of(written, |l| l.trim_start().starts_with(&format!("\"{name}\"")));
                    let mut keys = vec![name.clone()];
                    keys.extend(npm_programs(name).iter().map(|s| (*s).to_owned()));
                    // `eslint-plugin-react`, `@babel/preset-env`: settings write what follows.
                    for mark in ["eslint-plugin-", "eslint-config-", "babel-plugin-", "babel-preset-", "prettier-plugin-", "stylelint-config-", "@babel/plugin-", "@babel/preset-", "remark-", "rehype-", "@semantic-release/", "postcss-", "tailwindcss-", "cspell-dict-", "gulp-", "grunt-", "@capacitor-community/", "@tailwindcss/"] {
                        keys.extend(name.strip_prefix(mark).map(str::to_owned));
                    }
                    if let Some((scope, rest)) = name.split_once('/') {
                        keys.push(rest.to_owned());
                        // `@lezer/generator` installs `lezer-generator`.
                        keys.push(format!("{}-{rest}", scope.trim_start_matches('@')));
                        if rest.starts_with("eslint-") || rest == "cli" {
                            keys.push(scope.trim_start_matches('@').to_owned());
                        }
                    }
                    keys.retain(|k| k.len() > 1);
                    let mut bin = npm_bin(name, &locks, &beside);
                    let mut bin_unknown = false;
                    if bin.is_empty() {
                        // pnpm and yarn locks do not give the names of
                        // a `bin`: the last part of the name, and that
                        // part without `-cli` or `cli-`, are looked for.
                        if pnpm.is_some() || yarn {
                            bin = guessed_bin(name);
                            bin_unknown = pnpm.as_deref().is_some_and(|t| has_bin(t, name));
                        }
                    }
                    add(name, line, Kind::Npm, keys, table == "devDependencies", bin, bin_unknown);
                }
            }
        }
        "composer.json" => {
            let value: serde_json::Value = serde_json::from_str(written).unwrap_or_default();
            let lock: serde_json::Value = beside("composer.lock").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            for (name, _) in value["require"].as_object().into_iter().flatten() {
                let Some(package) = lock["packages"].as_array().into_iter().flatten().find(|p| p["name"].as_str() == Some(name)) else { continue };
                // Without a namespace of its own, a package acts by being there.
                let spaces: Vec<String> = package["autoload"]["psr-4"].as_object().into_iter().flatten().map(|(k, _)| k.trim_end_matches('\\').to_owned()).filter(|k| !k.is_empty()).collect();
                // `laravel/framework` suggests the drivers that its settings choose.
                let suggested = lock["packages"].as_array().into_iter().flatten().any(|p| p["suggest"].get(name).is_some());
                let acts = suggested || package["extra"]["laravel"].is_object() || package["autoload"]["files"].is_array() || package["type"].as_str().is_some_and(|t| t != "library");
                if spaces.is_empty() || acts {
                    continue;
                }
                let mut keys = spaces;
                keys.push(name.clone());
                add(name, line_of(written, |l| l.contains(&format!("\"{name}\""))), Kind::Php, keys, false, Vec::new(), false);
            }
        }
        "Gemfile" => {
            for (n, line) in written.lines().enumerate() {
                let line = line.trim_start();
                let Some(rest) = line.strip_prefix("gem ") else { continue };
                let gem = rest.trim_start().trim_start_matches(['"', '\'']).split(['"', '\'']).next().unwrap_or("");
                // A gem loaded for its effect says nothing; one that must be required by hand does.
                if gem.is_empty() || !line.contains("require: false") || ruby_tool(gem) {
                    continue;
                }
                add(gem, n as u32 + 1, Kind::Ruby, vec![gem.to_owned(), gem.replace('-', "/"), gem.replace('-', "_"), camel(gem)], false, Vec::new(), false);
            }
        }
        _ if name.ends_with(".csproj") => {
            for (n, line) in written.lines().enumerate() {
                let Some(rest) = line.split("<PackageReference Include=\"").nth(1) else { continue };
                let package = rest.split('"').next().unwrap_or("");
                let silent = ["Analyzer", "SourceLink", "Test", "Sdk", "Runtime", "Native", "coverlet", "Tools", "Build", "runtime.", "xunit", "Fody", "StyleCop", "Design", "Themes", "Fonts", "Desktop", "Diagnostics"].iter().any(|m| package.contains(m));
                if package.is_empty() || silent || line.contains("PrivateAssets") {
                    continue;
                }
                let parts: Vec<&str> = package.split('.').collect();
                let mut keys = vec![package.to_owned(), parts[0].to_owned()];
                keys.extend(parts.last().map(|s| (*s).to_owned()));
                add(package, n as u32 + 1, Kind::CSharp, keys, false, Vec::new(), false);
            }
        }
        "pyproject.toml" => {
            let value: toml::Value = written.parse().unwrap_or(toml::Value::Boolean(false));
            let listed = value.get("project").and_then(|p| p.get("dependencies")).and_then(toml::Value::as_array);
            let mut names: Vec<String> = listed.into_iter().flatten().filter_map(toml::Value::as_str).map(distribution).collect();
            let poetry = value.get("tool").and_then(|t| t.get("poetry")).and_then(|p| p.get("dependencies")).and_then(toml::Value::as_table);
            names.extend(poetry.into_iter().flatten().filter(|(_, v)| v.get("optional").is_none()).map(|(k, _)| k.clone()));
            let asked: HashSet<String> = ["uv.lock", "poetry.lock", "pdm.lock"].iter().filter_map(|l| beside(l)).flat_map(|t| required(&t)).collect();
            for name in names {
                // Another package needs it: the line only fixes its version.
                if asked.contains(&name.to_lowercase().replace('_', "-")) {
                    continue;
                }
                if let Some(keys) = python_keys(&name) {
                    let line = line_of(written, |l| l.trim_start().trim_start_matches(['"', '\'']).to_lowercase().starts_with(&name.to_lowercase()));
                    add(&name, line, Kind::Python, keys, false, Vec::new(), false);
                }
            }
        }
        _ if name.starts_with("requirements") && name.ends_with(".txt") && !written.contains("# via") => {
            for (n, line) in written.lines().enumerate() {
                let line = line.trim();
                if line.is_empty() || line.starts_with(['#', '-']) || line.contains("://") {
                    continue;
                }
                let name = distribution(line);
                // A comment beside a line says why it is there.
                if line.contains(" #") {
                    continue;
                }
                if let Some(keys) = python_keys(&name) {
                    add(&name, n as u32 + 1, Kind::Python, keys, false, Vec::new(), false);
                }
            }
        }
        _ => {}
    }
    out
}

/// The names of the `bin` of one package, as a lock or its own
/// package.json writes them: the keys of `bin`, or, for one path,
/// the last part of its name.
fn bin_of(package: Option<&serde_json::Value>, name: &str) -> Vec<String> {
    match package.and_then(|p| p.get("bin")) {
        Some(serde_json::Value::String(_)) => vec![name.rsplit('/').next().unwrap_or(name).to_owned()],
        Some(serde_json::Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn add_names(out: &mut Vec<String>, names: Vec<String>) {
    for name in names {
        if !out.contains(&name) {
            out.push(name);
        }
    }
}

/// The names of the `bin` of a dependency, from the locks beside its
/// manifest and from its own package.json under node_modules.
fn npm_bin(name: &str, locks: &[serde_json::Value], beside: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let key = format!("node_modules/{name}");
    for value in locks {
        add_names(&mut out, bin_of(value.get("packages").and_then(|p| p.get(key.as_str())), name));
        add_names(&mut out, value.get("dependencies").and_then(|d| d.get(name)).map_or_else(Vec::new, |p| bin_of(Some(p), name)));
    }
    if let Some(text) = beside(&format!("node_modules/{name}/package.json")) {
        let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        add_names(&mut out, bin_of(Some(&value), name));
    }
    out.retain(|n| n.len() > 1);
    out
}

/// The last part of a name, and that part without `-cli` or `cli-`.
fn guessed_bin(name: &str) -> Vec<String> {
    let last = name.rsplit('/').next().unwrap_or(name);
    let mut out = vec![last.to_owned()];
    if let Some(part) = last.strip_suffix("-cli").or_else(|| last.strip_prefix("cli-")) {
        out.push(part.to_owned());
    }
    out.retain(|n| n.len() > 1);
    out.dedup();
    out
}

/// Whether pnpm says, in the block of this package, `hasBin: true`.
fn has_bin(text: &str, name: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let key = line.trim().trim_end_matches(':').trim_matches(['"', '\'']);
        let at = key.strip_prefix(name).is_some_and(|r| r.starts_with('@')) || key.strip_prefix('/').and_then(|k| k.strip_prefix(name)).is_some_and(|r| r.starts_with('/'));
        if !at {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        for next in &lines[i + 1..] {
            if next.trim().is_empty() {
                continue;
            }
            if next.len() - next.trim_start().len() <= indent {
                break;
            }
            if next.trim() == "hasBin: true" {
                return true;
            }
        }
    }
    false
}

/// The texts of the strings of a code file, comments left out.
pub fn strings(text: &str, lang: sci_uast::Lang) -> Vec<String> {
    use sci_uast::Lang;
    let single = matches!(lang, Lang::Python | Lang::Ruby | Lang::Php | Lang::JavaScript | Lang::TypeScript);
    let back = matches!(lang, Lang::JavaScript | Lang::TypeScript | Lang::Go);
    let lines = matches!(lang, Lang::Python | Lang::Ruby | Lang::Php);
    let comments = crate::read::comments(lang, text);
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
                out.push(text[i + 3..i + 3 + end].to_owned());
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
            out.push(text[i + 1..j].to_owned());
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// `bin` is a whole word of a path or of a command in this string:
/// `node_modules/.bin/quire`, `"quire"`, `npx quire`.
pub fn bin_in_string(content: &str, bin: &str) -> bool {
    fn clean(t: &str) -> &str {
        t.trim_matches(['"', '\'', ',', ')', '(', '[', ']'])
    }
    for segment in content.split([';', '&', '|', '\n']) {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        for (i, token) in tokens.iter().enumerate() {
            let token = clean(token);
            if token.contains(['/', '\\']) && token.split(['/', '\\']).any(|part| part == bin) {
                return true;
            }
            if token == bin && (i == 0 || matches!(clean(tokens[i - 1]), "npx" | "pnpx" | "bunx" | "dlx" | "exec")) {
                return true;
            }
        }
    }
    false
}

/// Packages that others ask to find beside them, from a lock of npm, pnpm or bun.
fn peers(lock: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let depth = |line: &str| line.len() - line.trim_start().len();
    let mut within = None;
    for line in lock.lines() {
        if within.is_some_and(|d| depth(line) > d) {
            out.extend(line.trim().split_once(": ").map(|(n, _)| n.trim_matches(['"', '\'']).to_owned()));
            continue;
        }
        within = None;
        let Some(at) = line.find("peerDependencies").filter(|at| !line[at + 16..].starts_with("Meta")) else { continue };
        let rest = &line[at + 16..];
        match rest.split_once('{').and_then(|(_, r)| r.split_once('}')) {
            // All on one line.
            Some((list, _)) => out.extend(list.split(',').filter_map(|p| p.split_once(':')).map(|(n, _)| n.trim().trim_matches('"').to_owned())),
            None => within = Some(depth(line)),
        }
    }
    out
}

/// Packages that others of a Python lock need, those of the project left out.
fn required(lock: &str) -> HashSet<String> {
    let value: toml::Value = lock.parse().unwrap_or(toml::Value::Boolean(false));
    let mut out = HashSet::new();
    for package in value.get("package").and_then(toml::Value::as_array).into_iter().flatten() {
        let own = package.get("source").is_some_and(|s| s.get("virtual").is_some() || s.get("editable").is_some());
        match package.get("dependencies").filter(|_| !own) {
            Some(toml::Value::Array(list)) => out.extend(list.iter().filter_map(|d| d.get("name").and_then(toml::Value::as_str).or(d.as_str())).map(distribution)),
            Some(toml::Value::Table(table)) => out.extend(table.keys().map(|k| k.to_lowercase().replace('_', "-"))),
            _ => {}
        }
    }
    out
}

/// `uvicorn[standard]>=0.3 ; python_version > "3"`
fn distribution(line: &str) -> String {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).next().unwrap_or("").to_owned()
}

/// Packages that act by being installed, or that a compiler reads.
fn npm_silent(name: &str) -> bool {
    name.starts_with("@types/")
        || matches!(name, "typescript" | "tslib" | "core-js" | "regenerator-runtime" | "react-dom" | "react-native" | "react" | "sharp" | "encoding" | "bufferutil" | "utf-8-validate" | "jsdom" | "happy-dom" | "husky" | "lint-staged" | "@swc/helpers" | "@swc/core" | "@babel/core" | "@babel/runtime"
            | "autoprefixer" | "postcss" | "ts-node" | "tsx" | "globals" | "react-refresh" | "vite" | "less" | "sass" | "sass-embedded" | "stylus" | "terser" | "esbuild" | "lightningcss" | "rollup" | "webpack-cli" | "webpack-dev-server" | "react-is" | "react-test-renderer" | "@testing-library/dom" | "@capacitor/android" | "@capacitor/ios" | "@capacitor/cli" | "pg-hstore" | "expo-dev-client" | "electron")
        || name.starts_with("@vitest/")
        || name.starts_with("@esbuild/")
        || name.starts_with("@rollup/rollup-")
        || name.ends_with("-loader")
}

fn npm_programs(name: &str) -> &'static [&'static str] {
    match name {
        "@biomejs/biome" => &["biome"],
        "@playwright/test" => &["playwright"],
        "npm-run-all" | "npm-run-all2" => &["run-s", "run-p"],
        "@angular/cli" => &["ng"],
        "@nestjs/cli" => &["nest"],
        "dotenv-cli" => &["dotenv"],
        "@openai/codex" => &["codex"],
        "@changesets/cli" => &["changeset"],
        "@redocly/cli" => &["redocly"],
        "@formatjs/cli" => &["formatjs"],
        "wait-on" => &["wait-on"],
        "@tauri-apps/cli" => &["tauri"],
        "vue-tsc" => &["vue-tsc"],
        "typescript-eslint" => &["tseslint"],
        "prisma" => &["prisma", "@prisma/client"],
        "husky" => &[".husky"],
        _ => &[],
    }
}

fn ruby_tool(gem: &str) -> bool {
    matches!(gem, "bootsnap" | "brakeman" | "bundler-audit" | "kamal" | "thruster" | "tzinfo-data" | "image_processing" | "capistrano") || gem.contains("rubocop") || gem.contains("standard") || gem.contains("-rails") || gem.contains("lint")
}

fn camel(name: &str) -> String {
    name.split(['-', '_']).map(|p| p.chars().next().map_or(String::new(), |c| c.to_uppercase().chain(p.chars().skip(1)).collect())).collect()
}

/// Modules of a distribution whose name does not give them; `None` for what is
/// not imported at all.
fn python_keys(name: &str) -> Option<Vec<String>> {
    let lower = name.to_lowercase().replace(['_', '.'], "-");
    let silent = ["types-", "pytest", "mypy", "sphinx", "mkdocs", "flake8", "pylint", "stubs", "-plugin"].iter().any(|m| lower.contains(m))
        || matches!(lower.as_str(), "python" | "pip" | "wheel" | "" | "gunicorn" | "uvicorn" | "uvloop" | "httptools" | "gevent" | "eventlet" | "psycopg2" | "psycopg" | "psycopg-binary" | "asyncpg" | "aiosqlite" | "aiomysql" | "pymysql" | "email-validator"
            | "greenlet" | "cryptography" | "certifi" | "tzdata" | "lxml" | "openpyxl" | "xlrd" | "xlsxwriter" | "pyarrow" | "tabulate" | "h2" | "brotli" | "hiredis" | "argon2-cffi" | "bcrypt" | "black" | "ruff" | "isort" | "coverage" | "tox" | "nox" | "pre-commit" | "accelerate" | "sentencepiece" | "watchfiles" | "honcho" | "supervisor" | "watchdog" | "ipython" | "ipykernel" | "jupyter" | "notebook" | "debugpy" | "twine" | "build" | "itsdangerous" | "jinja2" | "fsspec" | "s3fs" | "numexpr" | "bottleneck" | "fastparquet" | "pysocks" | "socksio" | "blinker" | "backports-zoneinfo" | "cffi");
    if silent {
        return None;
    }
    let known: &[&str] = match lower.as_str() {
        "pyyaml" => &["yaml"],
        "pillow" => &["PIL"],
        "beautifulsoup4" => &["bs4"],
        "scikit-learn" => &["sklearn"],
        "scikit-image" => &["skimage"],
        "opencv-python" | "opencv-python-headless" | "opencv-contrib-python" => &["cv2"],
        "python-dateutil" => &["dateutil"],
        "pyjwt" => &["jwt"],
        "attrs" => &["attr", "attrs"],
        "pycryptodome" | "pycryptodomex" => &["Crypto", "Cryptodome"],
        "pyserial" => &["serial"],
        "pyopenssl" => &["OpenSSL"],
        "python-dotenv" => &["dotenv"],
        "python-jose" => &["jose"],
        "python-docx" => &["docx"],
        "python-pptx" => &["pptx"],
        "python-telegram-bot" => &["telegram"],
        "python-magic" => &["magic"],
        "python-slugify" => &["slugify"],
        "google-api-python-client" => &["googleapiclient", "apiclient"],
        "google-genai" | "google-generativeai" => &["google"],
        "google-cloud-storage" => &["google.cloud.storage"],
        "grpcio" => &["grpc"],
        "grpcio-tools" => &["grpc_tools"],
        "grpcio-status" => &["grpc_status"],
        "grpcio-health-checking" => &["grpc_health"],
        "grpcio-reflection" => &["grpc_reflection"],
        "protobuf" => &["google.protobuf"],
        "python-multipart" => &["multipart"],
        "mysqlclient" => &["MySQLdb"],
        "psycopg2-binary" => &["psycopg2"],
        "typing-extensions" => &["typing_extensions"],
        "setuptools" => &["setuptools", "pkg_resources"],
        "pytelegrambotapi" => &["telebot"],
        "protobuf3" => &["google"],
        "msgpack-python" => &["msgpack"],
        "pymupdf" => &["fitz", "pymupdf"],
        "faiss-cpu" | "faiss-gpu" => &["faiss"],
        "pywin32" => &["win32api", "win32con", "win32gui", "pythoncom", "win32com"],
        "pyusb" => &["usb"],
        "gitpython" => &["git"],
        "discord-py" => &["discord"],
        "sentry-sdk" => &["sentry_sdk"],
        "ruamel-yaml" => &["ruamel"],
        "kafka-python" => &["kafka"],
        "websocket-client" => &["websocket"],
        "pyzmq" => &["zmq"],
        "mysql-connector-python" => &["mysql"],
        "psutil" => &["psutil"],
        _ => &[],
    };
    let mut keys: Vec<String> = known.iter().map(|s| (*s).to_owned()).collect();
    let plain = lower.replace(['-', '.'], "_");
    // A distribution often takes the first or the last word of its name.
    for part in lower.split(['-', '.']).filter(|p| p.len() > 3 && !matches!(*p, "python" | "client" | "flask" | "django" | "google" | "tools")) {
        keys.push(part.to_owned());
    }
    for (from, to) in [("python-", ""), ("django-", ""), ("py", "")] {
        keys.extend(lower.strip_prefix(from).filter(|r| r.len() > 3).map(|r| format!("{to}{r}").replace('-', "_")));
    }
    keys.extend(lower.strip_suffix("-python").map(|r| r.replace('-', "_")));
    keys.push(plain);
    keys.push(lower);
    keys.push(name.to_owned());
    keys.sort();
    keys.dedup();
    Some(keys)
}

/// Is `key` in `text`, not inside a longer name?
pub fn holds(text: &str, key: &str) -> bool {
    named(text, &Finder::new(key))
}

/// The same with what looks for the key, made once.
pub fn named(text: &str, key: &Finder<'_>) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    key.find_iter(text.as_bytes()).filter(|at| text.is_char_boundary(*at)).any(|at| {
        let before = text[..at].chars().next_back();
        let after = text[at + key.needle().len()..].chars().next();
        !before.is_some_and(|c| part(c) || c == '-') && !after.is_some_and(|c| part(c) || c == '-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str, text: &str) -> Vec<String> {
        needs(path, text, |_| None).into_iter().map(|n| format!("{}:{}", n.name, n.line)).collect()
    }

    #[test]
    fn what_each_manifest_asks_for() {
        assert_eq!(read("package.json", "{\"dependencies\":{\n\"axios\":\"1\",\n\"@types/node\":\"1\"}}"), ["axios:2"]);
        assert_eq!(read("requirements.txt", "flask==1\n# note\nPyYAML>=5\ngunicorn\n"), ["flask:1", "PyYAML:3"]);
        assert_eq!(read("pyproject.toml", "[project]\ndependencies = [\n  \"httpx[http2]>=1\",\n]\n"), ["httpx:3"]);
        assert_eq!(read("Gemfile", "gem 'rails'\ngem 'ruby-prof', require: false\n"), ["ruby-prof:2"]);
        assert_eq!(read("a.csproj", "<PackageReference Include=\"Json.More\" Version=\"1\" />"), ["Json.More:1"]);
    }

    #[test]
    fn asked_for_by_another() {
        let pnpm = "packages:\n  a@1:\n    peerDependencies:\n      babel-x: ^1\n      '@s/y': '*'\n    engines: {node: 1}\n";
        let mut found: Vec<_> = peers(pnpm).into_iter().collect();
        found.sort();
        assert_eq!(found, ["@s/y", "babel-x"]);
        assert!(peers("\"a\": [\"a@1\", { \"peerDependencies\": { \"b\": \"1\", \"c\": \"2\" } }]").contains("c"));
        let uv = "[[package]]\nname='own'\nsource={virtual='.'}\ndependencies=[{name='direct'}]\n[[package]]\nname='direct'\ndependencies=[{name='deep'}]\n";
        assert_eq!(required(uv).into_iter().collect::<Vec<_>>(), ["deep"]);
        assert_eq!(read("package.json", "{\"devDependencies\":{\"jest\":\"1\",\"jest-environment-jsdom\":\"1\"}}"), ["jest:1"]);
    }

    #[test]
    fn a_path_crate_is_known_by_its_library_name() {
        let found = needs(
            "Cargo.toml",
            "[package]\nname='app'\n[dev-dependencies]\nfoo-bar={path='vendor/foo'}\n",
            |name| (name == "vendor/foo/Cargo.toml").then(|| "[lib]\nname='bar'\n".to_owned()),
        );
        assert_eq!(found.len(), 1);
        assert!(found[0].keys.contains(&"bar".to_owned()) && found[0].keys.contains(&"foo_bar".to_owned()), "{:?}", found[0].keys);
        assert_eq!(found[0].line, 4);
    }

    #[test]
    fn the_bin_of_a_dependency() {
        let lock = "{\"packages\":{\"node_modules/@acme/foo-cli\":{\"bin\":{\"foo\":\"bin/cli.js\"}}}}";
        let found = needs("tools/package.json", "{\"devDependencies\":{\"@acme/foo-cli\":\"1\"}}", |name| (name == "package-lock.json").then(|| lock.to_owned()));
        assert_eq!(found[0].bin, ["foo"]);
        assert!(!found[0].bin_unknown);
        let pnpm = "packages:\n  '@acme/foo-cli@1.0.0':\n    resolution: {integrity: x}\n    hasBin: true\n";
        let found = needs("package.json", "{\"devDependencies\":{\"@acme/foo-cli\":\"1\"}}", |name| (name == "pnpm-lock.yaml").then(|| pnpm.to_owned()));
        assert_eq!(found[0].bin, ["foo-cli", "foo"]);
        assert!(found[0].bin_unknown);
        assert!(bin_in_string("tools/node_modules/.bin/foo", "foo"));
        assert!(bin_in_string("npx foo --check", "foo"));
        assert!(bin_in_string("foo --check", "foo"));
        assert!(!bin_in_string("hello foo world", "foo"));
        assert!(!bin_in_string("food", "foo"));
    }

    #[test]
    fn a_key_is_a_whole_word() {
        assert!(holds("import 'date-fns/fp'", "date-fns") && !holds("import 'date-fns-tz'", "date-fns"));
        assert!(python_keys("PyYAML").is_some_and(|k| k.contains(&"yaml".to_owned())));
    }

    #[test]
    fn a_distribution_is_known_by_the_module_it_imports() {
        let has = |name: &str, module: &str| python_keys(name).is_some_and(|k| k.contains(&module.to_owned()));
        assert!(has("grpcio", "grpc") && has("grpcio-tools", "grpc_tools") && has("GRPCIO_TOOLS", "grpc_tools") && has("grpcio.tools", "grpc_tools"));
        assert!(has("grpcio-status", "grpc_status") && has("grpcio-health-checking", "grpc_health") && has("grpcio-reflection", "grpc_reflection"));
        assert!(has("protobuf", "google.protobuf") && has("python-multipart", "multipart") && has("mysqlclient", "MySQLdb"));
        assert!(has("psycopg2-binary", "psycopg2") && has("typing_extensions", "typing_extensions") && has("setuptools", "pkg_resources"));
        assert!(has("pytelegrambotapi", "telebot") && has("google-cloud-storage", "google.cloud.storage") && has("google_cloud_storage", "google.cloud.storage"));
        assert!(has("opencv-python-headless", "cv2") && has("discord.py", "discord") && has("discord_py", "discord") && has("attrs", "attr"));
        assert!(python_keys("pytest").is_none() && python_keys("gunicorn").is_none() && !has("requests", "grpc"));
    }
}
