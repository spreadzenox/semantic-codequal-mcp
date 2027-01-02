//! Which packages a project asks for by name, and where its package managers
//! put them. Nothing is run and nothing is downloaded: a package that is not
//! there, or that cannot be read, is left out.
use crate::api::{self, bare, Entry, Shape, Source};
use sci_uast::Lang;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A direct dependency that is installed.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    pub lang: Lang,
    pub name: String,
    pub version: String,
    /// Its own directory, or the one it shares with others.
    pub dir: PathBuf,
    /// File that changes when the package does.
    pub mark: PathBuf,
}

/// Directories of a project that hold no manifest of its own.
const FOREIGN: [&str; 9] = ["node_modules", "vendor", "target", "dist", "build", "testdata", "third_party", "bin", "obj"];
/// Directories searched for manifests.
const DIRS: usize = 600;
/// Files of a package, and bytes of one of them.
const FILES: usize = 6000;
const BYTES: u64 = 2_000_000;
/// Bytes of all of them: a few seconds of reading.
const WHOLE: usize = 16_000_000;

/// Names and versions asked for, by language.
type Asked = BTreeMap<Lang, BTreeMap<String, Option<String>>>;

/// Where packages are, besides the project: read from the environment once.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub python: Vec<PathBuf>,
    pub go: Vec<PathBuf>,
    pub rust: Vec<PathBuf>,
    pub ruby: Vec<PathBuf>,
    pub csharp: Vec<PathBuf>,
    pub include: Vec<PathBuf>,
    /// Lists of the files of system packages.
    pub lists: Option<PathBuf>,
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    out.sort();
    out
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// `lib/python3*/site-packages` of an environment.
fn site(env: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = list(&env.join("lib")).iter().filter(|p| name(p).starts_with("python3")).map(|p| p.join("site-packages")).collect();
    out.push(env.join("Lib/site-packages"));
    out.retain(|p| p.is_dir());
    out
}

impl Places {
    pub fn usual() -> Self {
        let var = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").or_else(|| var("USERPROFILE")).unwrap_or_default();
        let or = |v: &str, rest: &str| var(v).unwrap_or_else(|| home.join(rest));
        let mut python: Vec<PathBuf> = ["VIRTUAL_ENV", "CONDA_PREFIX"].iter().filter_map(|v| var(v)).flat_map(|e| site(&e)).collect();
        python.extend(site(&home.join(".local")));
        python.extend(["/usr/lib/python3/dist-packages", "/usr/local/lib/python3/dist-packages"].map(PathBuf::from));
        let go = var("GOMODCACHE").unwrap_or_else(|| or("GOPATH", "go").join("pkg/mod"));
        let mut ruby: Vec<PathBuf> = ["GEM_HOME", "BUNDLE_PATH"].iter().filter_map(|v| var(v)).collect();
        for root in [home.join(".rbenv/versions"), home.join(".rubies"), home.join(".rvm/gems"), home.join(".asdf/installs/ruby")] {
            ruby.extend(list(&root));
        }
        ruby.extend(["/var/lib/gems", "/usr/local/bundle", "/usr/local", "/usr", "/usr/share/rubygems-integration"].map(PathBuf::from));
        ruby.push(home.join(".gem"));
        ruby.push(home.join(".local/share/gem"));
        let ruby = ruby.iter().flat_map(|r| gems(r)).collect();
        Self {
            python,
            go: vec![go],
            rust: list(&or("CARGO_HOME", ".cargo").join("registry/src")),
            ruby,
            csharp: vec![or("NUGET_PACKAGES", ".nuget/packages")],
            include: ["/usr/include", "/usr/local/include", "/opt/homebrew/include"].map(PathBuf::from).to_vec(),
            lists: Some("/var/lib/dpkg/info".into()),
        }
    }
}

/// The `gems` directories below the home of a Ruby.
fn gems(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.join("gems")];
    for deeper in [root.join("ruby"), root.join("lib/ruby/gems"), root.to_owned()] {
        out.extend(list(&deeper).into_iter().map(|p| p.join("gems")));
    }
    out.retain(|p| p.is_dir());
    out
}

/// The installed direct dependencies of the project in `root` that serve one
/// of `langs`. Java and Kotlin have none here: Maven and Gradle keep compiled code,
/// with nothing beside it that says what it does. `files`: its sources, whose `#include` lines are the only
/// manifest C and C++ have.
pub fn find(root: &Path, langs: &BTreeSet<Lang>, files: &[String], places: &Places) -> Vec<Package> {
    let (asked, environments) = asked(root, langs);
    let mut out = BTreeSet::new();
    for (lang, names) in &asked {
        let mut dirs = match lang {
            Lang::Python => environments.iter().flat_map(|e| site(e)).collect(),
            Lang::Ruby => gems(&root.join("vendor/bundle")),
            Lang::Go | Lang::Php => vec![root.join("vendor")],
            _ => Vec::new(),
        };
        dirs.extend(match lang {
            Lang::Python => places.python.clone(),
            Lang::Go => places.go.clone(),
            Lang::Rust => places.rust.clone(),
            Lang::Ruby => places.ruby.clone(),
            Lang::CSharp => places.csharp.clone(),
            _ => Vec::new(),
        });
        out.extend(match lang {
            Lang::Swift => list(&root.join(".build/checkouts")).into_iter().filter_map(|dir| {
                let package = name(&dir).to_owned();
                let version = names.get(&package.to_ascii_lowercase())?.clone().unwrap_or_default();
                let mark = dir.join("Package.swift");
                mark.is_file().then_some(Package { lang: Lang::Swift, name: package, version, dir, mark })
            }).collect(),
            Lang::Python => python(&dirs, names),
            Lang::TypeScript => script(root, names),
            Lang::Php => php(&dirs[0], names),
            _ => versions(*lang, &dirs, names),
        });
    }
    if langs.contains(&Lang::C) {
        out.extend(headers(root, files, places));
    }
    out.into_iter().collect()
}

/// What the manifests ask for, and the Python environments of the project.
fn asked(root: &Path, langs: &BTreeSet<Lang>) -> (Asked, Vec<PathBuf>) {
    let (mut out, mut environments) = (Asked::new(), Vec::new());
    let mut stack = std::collections::VecDeque::from([(root.to_owned(), 0)]);
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop_front() {
        seen += 1;
        if seen > DIRS {
            break;
        }
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (path, file) = (entry.path(), entry.file_name());
            let file = file.to_string_lossy();
            if path.is_dir() {
                if path.join("pyvenv.cfg").exists() || file == ".venv" {
                    environments.push(path);
                } else if depth < 5 && !file.starts_with('.') && !FOREIGN.contains(&&*file) {
                    stack.push_back((path, depth + 1));
                }
                continue;
            }
            let Some((lang, read)) = manifest(&file).filter(|m| langs.contains(&m.0)) else { continue };
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            for (name, version) in read(&text, &dir) {
                let slot = out.entry(lang).or_default().entry(name).or_default();
                *slot = slot.take().or(version);
            }
        }
    }
    environments.sort();
    (out, environments)
}

type Names = Vec<(String, Option<String>)>;
type Read = fn(&str, &Path) -> Names;

fn manifest(file: &str) -> Option<(Lang, Read)> {
    Some(match file {
        "package.json" => (Lang::TypeScript, |t, _| {
            let json: serde_json::Value = serde_json::from_str(t).unwrap_or_default();
            let tables = ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"];
            tables.iter().filter_map(|k| json[k].as_object()).flat_map(|t| t.keys()).map(|k| (k.clone(), None)).collect()
        }),
        "composer.json" => (Lang::Php, |t, _| {
            let json: serde_json::Value = serde_json::from_str(t).unwrap_or_default();
            let tables = ["require", "require-dev"].iter().filter_map(|k| json[k].as_object());
            tables.flat_map(|t| t.keys()).filter(|k| k.contains('/')).map(|k| (k.to_lowercase(), None)).collect()
        }),
        "go.mod" => (Lang::Go, |t, _| {
            let lines = t.lines().filter(|l| !l.contains("// indirect")).map(|l| l.trim().trim_start_matches("require ").trim());
            let pair = |l: &str| {
                let mut words = l.split_whitespace();
                let (name, version) = (words.next()?, words.next()?);
                (name.contains('.') && version.starts_with('v')).then(|| (name.to_owned(), Some(version.to_owned())))
            };
            lines.filter_map(pair).collect()
        }),
        "Package.swift" => (Lang::Swift, |t, _| {
            t.split(".package(").skip(1).filter_map(|part| {
                let args = part.split(')').next()?;
                let url = args.split_once("url:")?.1.split('"').nth(1)?;
                let package = url.trim_end_matches('/').rsplit('/').next()?.trim_end_matches(".git");
                Some((package.to_ascii_lowercase(), None))
            }).collect()
        }),
        "Cargo.toml" => (Lang::Rust, crates),
        "Gemfile" => (Lang::Ruby, |t, dir| gemfile(t, dir)),
        "pyproject.toml" => (Lang::Python, pyproject),
        "setup.py" | "setup.cfg" | "Pipfile" => (Lang::Python, |t, _| {
            // Written by a program: the strings of its lists of requirements.
            let from = ["install_requires", "extras_require", "[packages]", "[dev-packages]"].iter().filter_map(|k| t.find(k)).min();
            let words = from.map_or("", |f| &t[f..]).split(['\'', '"', '\n']).map(str::trim);
            words.filter_map(requirement).take(200).collect()
        }),
        _ if file.ends_with(".gemspec") => (Lang::Ruby, |t, dir| gemfile(t, dir)),
        _ if file.starts_with("requirements") && file.ends_with(".txt") => (Lang::Python, |t, _| t.lines().filter_map(requirement).collect()),
        _ if file.ends_with(".csproj") || file == "Directory.Packages.props" || file == "Directory.Build.props" => (Lang::CSharp, |t, _| {
            let field = |tag: &str, name: &str| -> Option<String> {
                let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
                Some(tag[at..].split('"').next()?.to_owned())
            };
            let tags = t.split("<Package").skip(1).map(|x| x.split('>').next().unwrap_or(""));
            tags.filter_map(|tag| Some((field(tag, "Include")?.to_lowercase(), field(tag, "Version")))).collect()
        }),
        "packages.config" => (Lang::CSharp, |t, _| {
            let tags = t.split("<package ").skip(1);
            tags.filter_map(|tag| {
                let mut parts = tag.split('"').skip(1).step_by(2);
                Some((parts.next()?.to_lowercase(), parts.next().map(str::to_owned)))
            })
            .collect()
        }),
        _ => return None,
    })
}

/// `name[extra] >= 1.2 ; marker`
fn requirement(line: &str) -> Option<(String, Option<String>)> {
    let line = line.split(['#', ';']).next()?.trim();
    let end = line.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).unwrap_or(line.len());
    let (name, rest) = line.split_at(end);
    let ok = name.starts_with(|c: char| c.is_ascii_alphabetic()) && (rest.is_empty() || rest.trim_start().starts_with(['=', '>', '<', '~', '!', '[', '@', '(', '^', '*']));
    ok.then(|| (normal(name), None))
}

fn normal(name: &str) -> String {
    name.to_lowercase().replace(['_', '.'], "-")
}

fn pyproject(text: &str, _: &Path) -> Names {
    let Ok(all) = text.parse::<toml::Table>() else { return Vec::new() };
    let all = toml::Value::Table(all);
    let at = |path: &[&str]| path.iter().try_fold(&all, |v, k| v.get(k));
    let mut out = Vec::new();
    let mut add = |list: Option<&toml::Value>| {
        out.extend(list.and_then(|l| l.as_array()).into_iter().flatten().filter_map(|x| requirement(x.as_str()?)));
    };
    add(at(&["project", "dependencies"]));
    for group in [at(&["project", "optional-dependencies"]), at(&["dependency-groups"])] {
        group.and_then(|g| g.as_table()).into_iter().flatten().for_each(|(_, list)| add(Some(list)));
    }
    let mut tables = vec![at(&["tool", "poetry", "dependencies"]), at(&["tool", "poetry", "dev-dependencies"])];
    if let Some(groups) = at(&["tool", "poetry", "group"]).and_then(|g| g.as_table()) {
        tables.extend(groups.values().map(|g| g.get("dependencies")));
    }
    for table in tables.into_iter().flatten().filter_map(|t| t.as_table()) {
        out.extend(table.keys().filter(|k| *k != "python").map(|k| (normal(k), None)));
    }
    out
}

fn crates(text: &str, dir: &Path) -> Names {
    let Ok(all) = text.parse::<toml::Table>() else { return Vec::new() };
    // The lock file is next to the manifest of the workspace.
    let lock = dir.ancestors().take(6).find_map(|d| std::fs::read_to_string(d.join("Cargo.lock")).ok());
    let lock: BTreeMap<String, String> = lock
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| Some(t.get("package")?.as_array()?.iter().filter_map(|p| Some((p.get("name")?.as_str()?.to_owned(), p.get("version")?.as_str()?.to_owned()))).collect()))
        .unwrap_or_default();
    let mut tables: Vec<&toml::Table> = vec![&all];
    tables.extend(all.get("workspace").and_then(|w| w.as_table()));
    tables.extend(all.get("target").and_then(|t| t.as_table()).into_iter().flatten().filter_map(|(_, t)| t.as_table()));
    let kinds = ["dependencies", "dev-dependencies"];
    let every = tables.iter().flat_map(|t| kinds.iter().filter_map(|k| t.get(*k)?.as_table())).flatten();
    let own = |v: &toml::Value| v.get("path").is_some() || v.get("workspace").is_some();
    every
        .filter(|(_, v)| !own(v))
        .map(|(k, v)| {
            let name = v.get("package").and_then(|p| p.as_str()).unwrap_or(k);
            (name.to_owned(), lock.get(name).cloned())
        })
        .collect()
}

fn gemfile(text: &str, dir: &Path) -> Names {
    let lock = std::fs::read_to_string(dir.join("Gemfile.lock")).unwrap_or_default();
    // `    rack (3.0.1)`: four spaces, a gem that is installed.
    let locked: BTreeMap<&str, &str> = lock.lines().filter_map(|l| l.strip_prefix("    ")?.strip_suffix(')')?.split_once(" (")).filter(|x| !x.0.starts_with(' ')).collect();
    let calls = text.lines().map(str::trim).filter_map(|l| {
        let rest = l.strip_prefix("gem").or_else(|| Some(l.split_once("dependency")?.1))?;
        let rest = rest.trim_start_matches([' ', '(']);
        let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        rest[1..].split(quote).next()
    });
    calls.map(|n| (n.to_owned(), locked.get(n).map(|v| (*v).to_owned()))).collect()
}

fn python(sites: &[PathBuf], names: &BTreeMap<String, Option<String>>) -> Vec<Package> {
    let mut out = Vec::new();
    let mut found = BTreeSet::new();
    for site in sites {
        for info in list(site) {
            let Some((dist, version)) = name(&info).strip_suffix(".dist-info").and_then(|n| n.rsplit_once('-')) else { continue };
            let dist = normal(dist);
            if names.contains_key(&dist) && found.insert(dist.clone()) {
                out.push(Package { lang: Lang::Python, name: dist, version: version.to_owned(), dir: site.clone(), mark: info.join("RECORD") });
            }
        }
    }
    out
}

fn script(root: &Path, names: &BTreeMap<String, Option<String>>) -> Vec<Package> {
    // A workspace may keep some of them next to one of its packages.
    let mut homes = vec![root.join("node_modules")];
    for dir in list(root).into_iter().filter(|d| d.is_dir()) {
        homes.push(dir.join("node_modules"));
        if matches!(name(&dir), "packages" | "apps" | "libs" | "services") {
            homes.extend(list(&dir).into_iter().map(|d| d.join("node_modules")));
        }
    }
    homes.retain(|h| h.is_dir());
    let one = |name: &String| {
        homes.iter().find_map(|home| {
            let dir = home.join(name);
            let mark = dir.join("package.json");
            let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&mark).ok()?).ok()?;
            Some(Package { lang: Lang::TypeScript, name: name.clone(), version: json["version"].as_str().unwrap_or("").to_owned(), dir, mark })
        })
    };
    names.keys().filter(|n| !n.starts_with("@types/")).filter_map(one).collect()
}

fn php(vendor: &Path, names: &BTreeMap<String, Option<String>>) -> Vec<Package> {
    let mark = vendor.join("composer/installed.json");
    let json: serde_json::Value = std::fs::read_to_string(&mark).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let every = json["packages"].as_array().or_else(|| json.as_array()).into_iter().flatten();
    every
        .filter_map(|p| {
            let name = p["name"].as_str()?.to_lowercase();
            let dir = p["install-path"].as_str().map_or_else(|| vendor.join(&name), |i| vendor.join("composer").join(i));
            names.contains_key(&name).then(|| Package { lang: Lang::Php, name, version: p["version"].as_str().unwrap_or("").to_owned(), dir, mark: mark.clone() })
        })
        .collect()
}

/// `name-1.2.3`, `name@v1.2.3`, `name/1.2.3`: the version asked for, or the last one.
fn versions(lang: Lang, dirs: &[PathBuf], names: &BTreeMap<String, Option<String>>) -> Vec<Package> {
    let number = |v: &str| -> Vec<u64> { v.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect() };
    let mut out = Vec::new();
    for (name_, version) in names {
        let escaped: String = if lang == Lang::Go {
            name_.chars().flat_map(|c| if c.is_uppercase() { vec!['!', c.to_ascii_lowercase()] } else { vec![c] }).collect()
        } else {
            name_.clone()
        };
        let (above, own) = escaped.rsplit_once('/').unwrap_or(("", &escaped));
        let prefix = match lang {
            Lang::Go => format!("{own}@"),
            Lang::CSharp => String::new(),
            _ => format!("{own}-"),
        };
        let mut found: Vec<(bool, Vec<u64>, PathBuf, String)> = Vec::new();
        for dir in dirs {
            if lang == Lang::Go && dir.ends_with("vendor") {
                if dir.join(&escaped).is_dir() {
                    found.push((true, vec![], dir.join(&escaped), version.clone().unwrap_or_default()));
                }
                continue;
            }
            let dir = if lang == Lang::CSharp { dir.join(own) } else { dir.join(above) };
            let exact = version.as_ref().map(|v| dir.join(format!("{prefix}{v}"))).filter(|d| d.is_dir());
            if let Some(d) = exact {
                found.push((true, vec![], d, version.clone().unwrap_or_default()));
                continue;
            }
            for d in list(&dir) {
                if let Some(v) = name(&d).strip_prefix(&prefix).filter(|v| v.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit())) {
                    found.push((false, number(v), d.clone(), v.to_owned()));
                }
            }
        }
        if let Some((_, _, dir, version)) = found.into_iter().max() {
            let mark = match lang {
                Lang::Rust => dir.join("Cargo.toml"),
                _ => dir.clone(),
            };
            out.push(Package { lang, name: name_.clone(), version, dir, mark });
        }
    }
    out
}

/// The libraries whose headers the sources include.
fn headers(root: &Path, files: &[String], places: &Places) -> Vec<Package> {
    let mut asked = BTreeSet::new();
    for file in files.iter().take(3000) {
        use std::io::Read;
        let mut head = Vec::new();
        let opened = std::fs::File::open(root.join(file)).map(|f| f.take(16_000).read_to_end(&mut head));
        if opened.is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&head);
        let lines = text.lines().filter_map(|l| l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start().strip_prefix('<')?.split_once('>'));
        asked.extend(lines.map(|l| l.0.to_owned()));
    }
    // A header installed by a system package brings those of the package.
    let compiler = ["libc6-dev", "libstdc++", "linux-libc", "libgcc", "gcc", "clang"];
    let lists = places.lists.as_deref().map_or_else(Vec::new, list);
    let dev = lists.into_iter().filter(|p| p.extension().is_some_and(|e| e == "list") && !compiler.iter().any(|c| name(p).starts_with(c)));
    dev.filter_map(|mark| {
        let text = std::fs::read_to_string(&mark).ok()?;
        let mut owned = text.lines().filter_map(|l| Some(l.split_once("/include/")?.1));
        // Below `include`, or below the directory of a platform.
        let brings = owned.any(|o| asked.contains(o) || o.split_once('/').is_some_and(|x| asked.contains(x.1)));
        let dir = places.include.iter().find(|i| i.is_dir())?.clone();
        brings.then(|| Package { lang: Lang::C, name: name(&mark).split([':', '.']).next().unwrap_or("").to_owned(), version: String::new(), dir, mark })
    })
    .collect()
}

/// Every file of a package that may declare something for its users, by the
/// path its modules are named from.
fn files(p: &Package) -> (PathBuf, Vec<String>) {
    let wanted = |f: &str| {
        let private = f.split('/').any(|d| matches!(d, "tests" | "test" | "testdata" | "node_modules" | "spec" | "examples" | "benches" | "__pycache__" | "_vendor"));
        let kind = match p.lang {
            Lang::Python => f.ends_with(".py") || f.ends_with(".pyi"),
            Lang::Go => f.ends_with(".go") && !f.ends_with("_test.go") && !f.contains("internal/") && !f.contains("vendor/"),
            Lang::Rust => f.ends_with(".rs") && f.starts_with("src/"),
            Lang::Ruby => f.ends_with(".rb") && (f.starts_with("lib/") || f.starts_with("app/")),
            Lang::Php => f.ends_with(".php"),
            Lang::Swift => f.starts_with("Sources/") && f.ends_with(".swift"),
            Lang::CSharp => f.ends_with(".xml"),
            Lang::TypeScript => [".ts", ".mts", ".cts", ".js", ".mjs", ".cjs"].iter().any(|e| f.ends_with(e)) && !f.contains(".min.") && !f.contains(".umd."),
            _ => true,
        };
        kind && !private
    };
    let mut out = Vec::new();
    match p.lang {
        Lang::Python | Lang::C => {
            let record = std::fs::read_to_string(&p.mark).unwrap_or_default();
            let own = |l: &str| if p.lang == Lang::C { l.split_once("/include/").map(|x| x.1.to_owned()) } else { l.split(',').next().map(str::to_owned) };
            out.extend(record.lines().filter_map(own).filter(|f| wanted(f) && !f.starts_with('/') && !f.split('/').any(|p| p == "..")));
        }
        _ => {
            let mut stack = vec![p.dir.clone()];
            while let Some(dir) = stack.pop() {
                for path in list(&dir) {
                    if path.is_dir() {
                        // Another module, with its own version.
                        if !(p.lang == Lang::Go && path.join("go.mod").exists()) {
                            stack.push(path);
                        }
                    } else if let Some(f) = path.strip_prefix(&p.dir).ok().and_then(Path::to_str) {
                        let f = f.replace('\\', "/");
                        if wanted(&f) {
                            out.push(f);
                        }
                    }
                }
                if out.len() > 4 * FILES {
                    break;
                }
            }
        }
    }
    // What is near the top of a package is what its users call.
    out.sort_by_key(|f| (f.matches('/').count(), f.clone()));
    out.truncate(FILES);
    (p.dir.clone(), out)
}

/// What tells this package from another of the same name and version.
pub fn digest(p: &Package) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    let (dir, files) = files(p);
    for f in files {
        h.update(f.as_bytes());
        h.update(&std::fs::metadata(dir.join(&f)).map_or(0, |m| m.len()).to_le_bytes());
    }
    h.finalize().as_bytes()[..16].try_into().expect("16 bytes")
}

/// The public functions of a package.
pub fn read(p: &Package) -> Vec<Entry> {
    let (dir, files) = files(p);
    let open = |f: &String| {
        let path = dir.join(f);
        let small = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= BYTES);
        small.then(|| std::fs::read(&path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())).flatten()
    };
    if p.lang == Lang::CSharp {
        // One copy for each platform: the last names the most recent.
        let best = files.iter().filter(|f| f.starts_with("lib/") || f.starts_with("ref/")).filter_map(|f| f.rsplit_once('/')).map(|x| x.0).max_by_key(|d| platform(d));
        let of = |f: &&String| best.is_some_and(|b| f.rsplit_once('/').map(|x| x.0) == Some(b));
        return files.iter().filter(of).filter_map(|f| open(f)).flat_map(|t| crate::xml::read(&t, &p.name)).collect();
    }
    let mut shape = Shape { lang: p.lang, name: p.name.clone(), doors: Vec::new() };
    let mut sources: Vec<(String, String)> = Vec::new();
    match p.lang {
        Lang::Swift => {
            for file in &files {
                if let Some(module) = file.split('/').nth(1) {
                    shape.doors.push((api::key(p.lang, file), module.to_owned()));
                }
            }
        }
        Lang::TypeScript => return script_read(p, &files, &open),
        Lang::Rust => {
            let root = if files.iter().any(|f| f == "src/lib.rs") { "src/lib" } else { "src/main" };
            shape.doors.push((root.into(), p.name.replace('-', "_")));
        }
        _ => {}
    }
    let mut read = 0;
    for f in &files {
        if let Some(text) = open(f) {
            read += text.len();
            sources.push((f.clone(), text));
        }
        if read > WHOLE {
            break;
        }
    }
    let sources: Vec<Source> = sources.iter().map(|(path, text)| Source { path, text }).collect();
    api::read(&shape, &sources)
}

/// `lib/net8.0` after `lib/netstandard2.0` after `lib/net45`.
fn platform(dir: &str) -> (u8, u32) {
    let name = dir.rsplit('/').next().unwrap_or("");
    let number: String = name.chars().filter(char::is_ascii_digit).collect();
    let kind = if name.starts_with("netstandard") { 1 } else if name.contains('.') && name.starts_with("net") && !name.contains('-') { 2 } else { 0 };
    (kind, number.parse().unwrap_or(0))
}

/// A script package, followed from the modules its manifest opens.
fn script_read(p: &Package, files: &[String], open: &dyn Fn(&String) -> Option<String>) -> Vec<Entry> {
    let read_at = |dir: &Path, files: &[String], open: &dyn Fn(&String) -> Option<String>| -> Vec<Entry> {
        let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else { return Vec::new() };
        let home = format!("node_modules/{}/", p.name);
        let unit = sci_resolve::manifest(&format!("{home}package.json"), &text);
        let known: BTreeSet<&str> = files.iter().map(String::as_str).collect();
        let file = |place: &str| -> Option<String> {
            let place = bare(place);
            let ends = [".d.ts", ".d.mts", ".d.cts", "/index.d.ts", ".ts", ".js", ".mjs", ".cjs", "/index.ts", "/index.js", "/index.mjs"];
            ends.iter().map(|e| format!("{place}{e}")).find(|f| known.contains(f.as_str()))
        };
        let mut doors = Vec::new();
        for (fact, to) in &unit.exports {
            let (Some(said), sci_resolve::unit::Ex::Tuple(to)) = (fact.strip_prefix("package:"), to) else { continue };
            let places = to.iter().filter_map(|e| if let sci_resolve::unit::Ex::Exact(_, p) = e { p.strip_prefix(&home) } else { None });
            let mut found: Vec<String> = places.filter(|p| !p.contains('*')).filter_map(|p| file(p)).collect();
            // A declaration says more than the code next to it.
            found.sort_by_key(|f| !f.contains(".d."));
            if let Some(f) = found.into_iter().next() {
                doors.push((f, said.replace(&unit_name(&text), &p.name)));
            }
        }
        doors.truncate(200);
        let mut todo: Vec<String> = doors.iter().map(|d| d.0.clone()).collect();
        let mut taken: BTreeMap<String, String> = BTreeMap::new();
        while let Some(f) = todo.pop() {
            if taken.contains_key(&f) || taken.len() > 1500 {
                continue;
            }
            let Some(text) = open(&f) else { continue };
            let dir = f.rsplit_once('/').map_or("", |x| x.0);
            for quoted in text.split(['\'', '"']).skip(1).step_by(1).filter(|q| q.starts_with('.') && q.len() < 120 && !q.contains(['\n', ' '])) {
                let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
                for part in quoted.split('/') {
                    match part {
                        "." | "" => {}
                        ".." => {
                            parts.pop();
                        }
                        x => parts.push(x),
                    }
                }
                todo.extend(file(&parts.join("/")));
            }
            taken.insert(f, text);
        }
        let shape = Shape { lang: Lang::TypeScript, name: p.name.clone(), doors: doors.into_iter().map(|(f, said)| (bare(&f).to_owned(), said)).collect() };
        let sources: Vec<Source> = taken.iter().map(|(path, text)| Source { path, text }).collect();
        api::read(&shape, &sources)
    };
    let own = read_at(&p.dir, files, open);
    if !own.is_empty() && files.iter().any(|f| f.contains(".d.")) {
        return own;
    }
    // Described apart: `@types/name`.
    let typed = p.name.trim_start_matches('@').replace('/', "__");
    let above = p.dir.ancestors().nth(if p.name.starts_with('@') { 2 } else { 1 });
    let types = Package { dir: above.unwrap_or(Path::new("")).join("@types").join(typed), ..p.clone() };
    let (dir, files) = self::files(&types);
    let open = |f: &String| std::fs::read_to_string(dir.join(f)).ok();
    let described = read_at(&dir, &files, &open);
    if described.is_empty() { own } else { described }
}

fn unit_name(text: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let name = json["name"].as_str().unwrap_or("");
    match name.strip_prefix("@types/") {
        Some(n) => n.split_once("__").map_or(n.to_owned(), |(s, n)| format!("@{s}/{n}")),
        None => name.to_owned(),
    }
}
