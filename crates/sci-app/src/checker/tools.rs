//! Which tool reads which file, and what it says.
use super::copy::Copy;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Run by Python with `-I`: neither the project nor its folder is on its path.
const NAMES: &str = include_str!("names.py");

/// Folders of headers given to a compiler that nothing says how to run.
const HEADERS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Tool {
    Python,
    Php,
    Ruby,
    Node,
    Go,
    C,
    Java,
    Swift,
    /// The TypeScript of the machine, or with `true` the one of the project.
    Types(bool),
    Cargo,
    Dotnet,
}
use Tool::*;

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Python => "python",
            Php => "php -l",
            Ruby => "ruby -c",
            Node => "node --check",
            Go => "go vet",
            C => "the C compiler",
            Java => "javac",
            Swift => "swiftc -typecheck",
            Types(_) => "tsc",
            Cargo => "cargo check",
            Dotnet => "dotnet build",
        }
    }

    /// What it means that this tool has nothing to say.
    pub fn praise(self) -> &'static str {
        match self {
            Python => "syntax and the names of each file checked by python, not run",
            Php => "syntax checked by php -l, not run",
            Ruby => "syntax checked by ruby -c, not run",
            Node => "syntax checked by node --check, not run",
            Go => "checked by go vet",
            C => "types checked by the C compiler",
            Java => "types checked by javac",
            Swift => "types checked by swiftc",
            Types(_) => "types checked by tsc",
            Cargo => "checked by cargo check",
            Dotnet => "built by dotnet",
        }
    }

    /// Whether it needs more than the files themselves.
    pub fn whole(self) -> bool {
        !matches!(self, Python | Php | Ruby)
    }
}

/// One command: for these files, or for the package in this folder that holds them.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Job {
    pub tool: Tool,
    folder: String,
    pub files: Vec<String>,
}

#[derive(Clone, Default, Debug)]
pub struct Said {
    pub right: bool,
    /// The first thing it refuses.
    pub first: String,
    /// All of them, without their places: a correction moves lines.
    pub errors: BTreeSet<String>,
    /// Whether it read the rest all the same: a library that is not there stops some.
    pub whole: bool,
}

impl Said {
    fn right() -> Self {
        Self { right: true, ..Self::default() }
    }

    fn wrong(first: String, errors: BTreeSet<String>, whole: bool) -> Self {
        let errors = if errors.is_empty() { BTreeSet::from([first.clone()]) } else { errors };
        Self { right: false, first, errors, whole }
    }
}

/// The commands that these files need, or why nothing can read one of them.
pub fn jobs(root: &Path, paths: &BTreeSet<String>, auto: bool) -> Result<Vec<Job>, String> {
    let mut out = BTreeMap::<(Tool, String), Vec<String>>::new();
    for path in paths {
        // A program without an ending goes by what its first line says.
        let source = if path.rsplit('/').next().is_some_and(|n| n.contains('.')) { String::new() } else { sci_engine::files::text(&root.join(path)).unwrap_or_default() };
        let told = sci_langs::script::told(path, &source);
        let end = told.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or("", |n| n.1);
        let asked = |tool: Tool, file: &str| match (auto, above(root, path, |n| n == file)) {
            (false, _) if program(root, &[tool.name().split(' ').next().unwrap_or("")]).is_err() => Err(format!("{} is not on this machine", tool.name().split(' ').next().unwrap_or(""))),
            (false, _) => Err(format!("{} would run code of the project: `--check auto` allows it", tool.name())),
            (true, None) => Err(format!("no {file} above {path}")),
            (true, Some(folder)) => Ok((tool, folder)),
        };
        let key = match end {
            "py" | "pyi" => (Python, String::new()),
            "php" => (Php, String::new()),
            "rb" | "rake" => (Ruby, String::new()),
            "js" | "mjs" | "cjs" => (Node, String::new()),
            "go" => (Go, above(root, path, |n| n == "go.mod").ok_or("no go.mod above it")?),
            "c" | "cc" | "cpp" | "cxx" | "m" | "mm" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m" => (C, String::new()),
            "java" => (Java, String::new()),
            "swift" => (Swift, module(path).ok_or("the files of its module are not known")?),
            "ts" | "tsx" | "mts" | "cts" => {
                let folder = above(root, path, |n| n == "tsconfig.json").ok_or("no tsconfig.json above it")?;
                (Types(auto), folder)
            }
            "rs" => asked(Cargo, "Cargo.toml")?,
            "cs" => {
                let (tool, folder) = match above(root, path, |n| n.ends_with(".csproj")) {
                    Some(folder) if auto => (Dotnet, folder),
                    _ => asked(Dotnet, "a .csproj")?,
                };
                (tool, folder)
            }
            "" => return Err(format!("nothing says the language of {path}")),
            _ => return Err(format!("no tool known for .{end} files")),
        };
        out.entry(key).or_default().push(path.clone());
    }
    Ok(out.into_iter().map(|((tool, folder), files)| Job { tool, folder, files }).collect())
}

/// The nearest folder above a file that holds one of this name.
fn above(root: &Path, path: &str, named: impl Fn(&str) -> bool) -> Option<String> {
    Path::new(path).ancestors().skip(1).find(|folder| std::fs::read_dir(root.join(folder)).is_ok_and(|mut l| l.any(|e| e.is_ok_and(|e| e.file_name().to_str().is_some_and(&named))))).map(|f| f.to_string_lossy().into_owned())
}

/// `Sources/Shop/Price.swift`: the folder that Swift compiles as one.
fn module(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let at = parts.iter().position(|p| *p == "Sources" || *p == "Tests")?;
    (parts.len() > at + 2).then(|| parts[..at + 2].join("/"))
}

/// A program of the machine: one that the project brings is not, whatever PATH says.
fn program(root: &Path, names: &[&str]) -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = std::env::split_paths(&path).filter(|f| f.is_absolute() && !f.canonicalize().is_ok_and(|f| f.starts_with(root))).collect();
    let found = names.iter().flat_map(|n| folders.iter().map(move |f| f.join(format!("{n}{}", std::env::consts::EXE_SUFFIX)))).find(|p| p.is_file());
    found.ok_or_else(|| format!("{} is not on this machine", names[0]))
}

/// How a command ended and what it wrote, or that it took too long.
fn run(command: &mut Command, copy: &Copy, most: Duration) -> io::Result<Result<(ExitStatus, String), String>> {
    let at = copy.beside("said");
    let file = File::create(&at)?;
    command.stdin(Stdio::null()).stdout(file.try_clone()?).stderr(file).env("LC_ALL", "C").env("NO_COLOR", "1");
    // What it starts ends with it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(why) => return Ok(Err(format!("{} does not start ({why})", command.get_program().to_string_lossy()))),
    };
    let began = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Ok((status, String::from_utf8_lossy(&std::fs::read(&at)?).into_owned())));
        }
        if began.elapsed() > most {
            if cfg!(unix) {
                let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).stderr(Stdio::null()).status();
            }
            let _ = child.kill();
            child.wait()?;
            let name = Path::new(command.get_program()).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            return Ok(Err(format!("{name} took more than {} s", most.as_secs())));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Job {
    pub fn run(&self, copy: &Copy, most: Duration) -> io::Result<Result<Said, String>> {
        let there: Vec<PathBuf> = self.files.iter().map(|f| copy.at(f)).filter(|f| f.is_file()).collect();
        if there.is_empty() && matches!(self.tool, Python | Php | Ruby | Node | Java) {
            return Ok(Ok(Said::right()));
        }
        let command = |names: &[&str]| program(&copy.root, names).map(|p| {
            let mut c = Command::new(p);
            c.current_dir(copy.beside("empty"));
            c
        });
        // Each file by itself: these read one.
        let each = |names: &[&str], flags: &[&str]| -> io::Result<Result<Said, String>> {
            for file in &there {
                let mut c = match command(names) {
                    Ok(c) => c,
                    Err(why) => return Ok(Err(why)),
                };
                match run(c.args(flags).arg(file), copy, most)? {
                    Ok((status, _)) if status.success() => {}
                    Ok((_, text)) => return Ok(Ok(Said::wrong(first(&text, copy), BTreeSet::new(), false))),
                    Err(why) => return Ok(Err(why)),
                }
            }
            Ok(Ok(Said::right()))
        };
        let c = match self.tool {
            Php => return each(&["php"], &["-n", "-l"]),
            Ruby => return each(&["ruby"], &["--disable=gems", "-c"]),
            Node => return each(&["node"], &["--check"]),
            C => return self.c(copy, most),
            Types(own) => return self.types(copy, own, most),
            Python => command(&["python3", "python"]).map(|mut c| {
                c.args(["-I", "-W", "ignore", "-c", NAMES]).args(&there);
                c
            }),
            Go => match self.left_out(copy, most)? {
                Some(why) => Err(why),
                None => self.go(copy).map(|mut c| {
                    c.arg("vet").args(self.packages());
                    c
                }),
            },
            Java => command(&["javac"]).map(|mut c| {
                // Without a class path of its own it would take a plugin from the current folder.
                let empty = copy.beside("empty");
                c.args(["-J-Duser.language=en", "-proc:none", "-implicit:none", "-nowarn", "-Xlint:none", "-Xmaxerrs", "100000", "-encoding", "UTF-8", "-d"]);
                c.arg(copy.beside("classes")).arg("-cp").arg(&empty).arg("-processorpath").arg(&empty).arg("-sourcepath").arg(sources(copy, &there)).args(&there);
                c
            }),
            Swift => command(&["swiftc"]).map(|mut c| {
                c.args(["-typecheck", "-module-name", "Checked"]).args(below(&copy.at(&self.folder), "swift"));
                c
            }),
            Cargo => command(&["cargo"]).map(|mut c| {
                c.current_dir(copy.at(&self.folder)).args(["check", "--offline", "--tests", "--quiet", "--message-format", "short", "--target-dir"]).arg(copy.beside("target"));
                c
            }),
            Dotnet => command(&["dotnet"]).map(|mut c| {
                c.current_dir(copy.at(&self.folder)).args(["build", "-nologo", "-v", "q", "-clp:ErrorsOnly", "-nodeReuse:false"]);
                // The packages already there are the only source: nothing is fetched.
                let packages = std::env::var_os("NUGET_PACKAGES").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".nuget/packages")));
                c.arg("--source").arg(packages.unwrap_or_else(|| copy.beside("empty")));
                c
            }),
        };
        let mut c = match c {
            Ok(c) => c,
            Err(why) => return Ok(Err(why)),
        };
        let (status, text) = match run(&mut c, copy, most)? {
            Ok(end) => end,
            Err(why) => return Ok(Err(why)),
        };
        if self.tool == Cargo && status.success() {
            if let Some(file) = there.iter().find(|f| !self.compiled(copy, f)) {
                return Ok(Err(format!("cargo check does not read {} here", file.strip_prefix(copy.at("")).unwrap_or(file).display())));
            }
        }
        let (errors, whole) = match self.tool {
            Go => findings(&text, copy),
            Java => (known(errors(&text, copy)), true),
            tool => (errors(&text, copy), tool == Python),
        };
        Ok(Ok(if status.success() && errors.is_empty() { Said::right() } else { Said::wrong(first(&text, copy), errors, whole) }))
    }

    /// Whether Cargo read this file: one behind a `cfg` of another system is not.
    fn compiled(&self, copy: &Copy, file: &Path) -> bool {
        // It names the files from the workspace, and those of others in full.
        let workspace = Path::new(&self.folder).ancestors().find(|a| std::fs::read_to_string(copy.at("").join(a).join("Cargo.toml")).is_ok_and(|t| t.contains("[workspace")));
        let from = copy.at("").join(workspace.unwrap_or(Path::new(&self.folder)));
        let near = file.strip_prefix(&from).unwrap_or(file);
        below(&copy.beside("target/debug"), "d").iter().any(|d| std::fs::read_to_string(d).is_ok_and(|t| t.split_whitespace().map(|w| Path::new(w.trim_end_matches(':'))).any(|w| w == file || w == near)))
    }

    fn go(&self, copy: &Copy) -> Result<Command, String> {
        let mut c = Command::new(program(&copy.root, &["go"])?);
        // The version that the project asks for, when it is already there: nothing is fetched.
        c.current_dir(copy.at(&self.folder)).env("GOPROXY", "off").env("GOFLAGS", "").env("CGO_ENABLED", "0");
        Ok(c)
    }

    fn packages(&self) -> BTreeSet<String> {
        let folder = |f: &String| Path::new(f).parent().and_then(|p| p.strip_prefix(&self.folder).ok()).map(|p| format!("./{}", p.display()));
        self.files.iter().filter_map(folder).collect()
    }

    /// A file of another system, that Go would leave out without a word.
    fn left_out(&self, copy: &Copy, most: Duration) -> io::Result<Option<String>> {
        let mut c = match self.go(copy) {
            Ok(c) => c,
            Err(why) => return Ok(Some(why)),
        };
        c.args(["list", "-e", "-f", r#"{{range .IgnoredGoFiles}}{{$.Dir}}/{{.}}{{"\n"}}{{end}}"#]).args(self.packages());
        Ok(match run(&mut c, copy, most)? {
            Ok((_, text)) => self.files.iter().find(|f| text.lines().any(|l| l.ends_with(&format!("/{f}")))).map(|f| format!("go does not build {f} here")),
            Err(why) => Some(why),
        })
    }

    /// As the project compiles each file, without what would write or load anything.
    fn c(&self, copy: &Copy, most: Duration) -> io::Result<Result<Said, String>> {
        let database = ["compile_commands.json", "build/compile_commands.json"].iter().find_map(|p| std::fs::read(copy.root.join(p)).ok());
        let commands = database.and_then(|t| serde_json::from_slice::<Vec<serde_json::Value>>(&t).ok());
        // Without it, the folders of the headers may be enough: the file compiles as it is, or it is not known.
        let headers = || {
            let folders: BTreeSet<PathBuf> = ["h", "hpp", "hh"].iter().flat_map(|e| below(&copy.at(""), e)).flat_map(|h| h.ancestors().skip(1).take(2).map(Path::to_owned).collect::<Vec<_>>()).filter(|f| f.starts_with(copy.at(""))).take(HEADERS).collect();
            folders.iter().map(|f| format!("-I{}", f.display())).collect::<Vec<_>>()
        };
        for file in &self.files {
            let from = copy.root.join(file);
            let found = commands.iter().flatten().find(|c| {
                let folder = Path::new(c["directory"].as_str().unwrap_or(""));
                c["file"].as_str().and_then(|f| folder.join(f).canonicalize().ok()).is_some_and(|f| f == from)
            });
            if commands.is_some() && found.is_none() {
                return Ok(Err(format!("compile_commands.json does not have {file}")));
            }
            let words: Vec<String> = match found.map(|e| (e["arguments"].as_array(), e["command"].as_str())) {
                Some((Some(list), _)) => list.iter().filter_map(|w| w.as_str().map(str::to_owned)).collect(),
                Some((None, line)) => split(line.unwrap_or("")),
                None => Vec::new(),
            };
            let plus = file.rsplit('.').next().is_some_and(|e| !matches!(e, "c" | "m"));
            let clang = words.first().is_some_and(|w| w.contains("clang"));
            let names: &[&str] = match (clang, plus) {
                (true, true) => &["clang++", "g++", "c++"],
                (true, false) => &["clang", "gcc", "cc"],
                (false, true) => &["g++", "c++", "clang++"],
                (false, false) => &["gcc", "cc", "clang"],
            };
            let mut c = match program(&copy.root, names) {
                Ok(p) => Command::new(p),
                Err(why) => return Ok(Err(why)),
            };
            let flags = found.map_or_else(headers, |e| harmless(&words, Path::new(e["directory"].as_str().unwrap_or("")), copy));
            c.current_dir(copy.beside("empty")).args(["-fsyntax-only", "-w"]).args(flags).arg(copy.at(file));
            match run(&mut c, copy, most)? {
                Ok((status, _)) if status.success() => {}
                Ok((_, text)) => return Ok(Ok(Said::wrong(first(&text, copy), BTreeSet::new(), false))),
                Err(why) => return Ok(Err(why)),
            }
        }
        Ok(Ok(Said::right()))
    }

    /// A project may have several configurations: the first that reads all the files.
    fn types(&self, copy: &Copy, own: bool, most: Duration) -> io::Result<Result<Said, String>> {
        copy.libraries(&self.folder)?;
        let mut c = Vec::new();
        let brought = Path::new(&self.folder).ancestors().map(|a| copy.root.join(a).join("node_modules/typescript/bin/tsc")).find(|p| p.is_file());
        match (own, brought) {
            (true, Some(script)) => match program(&copy.root, &["node"]) {
                Ok(node) => c.extend([node, script]),
                Err(why) => return Ok(Err(why)),
            },
            (own, brought) => match program(&copy.root, &["tsc"]) {
                Ok(tsc) => c.push(tsc),
                Err(_) if !own && brought.is_some() => return Ok(Err("the only tsc is in node_modules: `--check auto` runs it".into())),
                Err(why) => return Ok(Err(why)),
            },
        }
        let folder = copy.at(&self.folder);
        let mut settings: Vec<PathBuf> = std::fs::read_dir(&folder)?.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("tsconfig") && n.ends_with(".json"))).collect();
        settings.sort_by_key(|p| (!p.ends_with("tsconfig.json"), p.clone()));
        settings.truncate(3);
        let there: Vec<&String> = self.files.iter().filter(|f| copy.at(f).is_file()).collect();
        // A script that none of them reads: with the same options, by itself.
        let alone = folder.join("tsconfig.sci-check.json");
        let files: Vec<PathBuf> = there.iter().map(|f| copy.at(f)).collect();
        std::fs::write(&alone, serde_json::json!({"extends": "./tsconfig.json", "files": files, "include": ["**/*.d.ts"], "references": []}).to_string())?;
        settings.retain(|s| *s != alone);
        settings.push(alone);
        for settings in &settings {
            let mut c = {
                let mut first = Command::new(&c[0]);
                first.args(&c[1..]);
                first
            };
            c.current_dir(&folder).args(["--noEmit", "--pretty", "false", "--listFiles", "-p"]).arg(settings);
            let (status, text) = match run(&mut c, copy, most)? {
                Ok(end) => end,
                Err(why) => return Ok(Err(why)),
            };
            if there.iter().all(|f| text.lines().any(|l| l.ends_with(&format!("/project/{f}")))) {
                let errors = errors(&text, copy);
                return Ok(Ok(if status.success() { Said::right() } else { Said::wrong(first(&text, copy), errors, true) }));
            }
        }
        Ok(Err("no tsconfig.json reads all its files".into()))
    }
}

/// The lines that are errors, without the places they are at.
fn errors(text: &str, copy: &Copy) -> BTreeSet<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // The end of what cargo says, not a reason.
        if line.contains("error: could not compile") {
            continue;
        }
        if let Some(at) = ["error: ", "error TS", "error CS", "error["].iter().filter_map(|w| line.find(w)).min() {
            out.push(plain(&line[at..], copy));
        } else if let (Some(last), true) = (out.last_mut(), line.starts_with("symbol:")) {
            // javac says on another line what it does not find.
            // The values given to a method that is not there may have changed.
            *last += &format!(", {}", line.split_once('(').filter(|_| line.contains("method ")).map_or(line, |(l, _)| l));
        }
    }
    out.into_iter().collect()
}

/// Libraries are not given to javac: where one is missing, so are its classes, and
/// a correction that writes the type of a variable may be the first to name one.
fn known(errors: BTreeSet<String>) -> BTreeSet<String> {
    let absent = |e: &String| e.starts_with("error: package ") && e.ends_with(" does not exist");
    let some = errors.iter().any(absent);
    errors.into_iter().map(|e| if some && (absent(&e) || e.contains("symbol:   class ")) { LIBRARY.to_owned() } else { e }).collect()
}

const LIBRARY: &str = "error: a library is not there";

fn plain(line: &str, copy: &Copy) -> String {
    sci_uast::cut(&line.replace(&*copy.at("").to_string_lossy(), ""), 301)
}

/// `a.go:3:4: words`
fn placed(line: &str) -> Option<&str> {
    let number = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = line.splitn(4, ':').collect();
    match parts[..] {
        [_, l, c, words] if number(l) && number(c) => Some(words.trim()),
        _ => None,
    }
}

/// What `go vet` finds; it reads no package further than a type that is wrong.
fn findings(text: &str, copy: &Copy) -> (BTreeSet<String>, bool) {
    let lines = || text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    let found = lines().filter_map(|l| placed(l.strip_prefix("vet: ").unwrap_or(l))).map(|w| plain(w, copy)).collect();
    (found, lines().all(|l| !l.starts_with("vet: ") && (l.starts_with('\t') || placed(l).is_some())))
}

fn first(text: &str, copy: &Copy) -> String {
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines().find(|l| l.to_lowercase().contains("error") && !l.contains("error: could not compile")).or_else(|| lines().find(|l| placed(l).is_some())).or_else(|| lines().last());
    plain(first.unwrap_or("it says nothing"), copy)
}

fn below(folder: &Path, end: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => out.extend(below(&entry.path(), end)),
            Ok(kind) if kind.is_file() && entry.path().extension().is_some_and(|e| e == end) => out.push(entry.path()),
            _ => {}
        }
    }
    out.sort();
    out
}

/// Where the packages of Java start: the folders of these files, and those beside
/// them in the project.
fn sources(copy: &Copy, files: &[PathBuf]) -> OsString {
    let mut roots = BTreeSet::new();
    for file in files {
        let text = std::fs::read(file).map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or_default();
        let package = text.lines().find_map(|l| l.trim().strip_prefix("package ")).and_then(|l| l.split(';').next()).unwrap_or("").trim().replace('.', "/");
        let folder = file.parent().unwrap_or(file);
        if folder.ends_with(&package) {
            roots.extend(folder.ancestors().nth(Path::new(&package).components().count()).map(Path::to_owned));
        }
    }
    let mut walk = vec![copy.at("")];
    while let Some(folder) = walk.pop() {
        for name in ["src/main/java", "src/test/java"] {
            if folder.join(name).is_dir() {
                roots.insert(folder.join(name));
            }
        }
        let inside = folder.strip_prefix(copy.at("")).map_or(0, |p| p.components().count());
        if inside < 3 && !folder.ends_with("src") {
            walk.extend(std::fs::read_dir(&folder).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|k| k.is_dir())).map(|e| e.path()));
        }
    }
    std::env::join_paths(roots).unwrap_or_default()
}

/// Only what says where the headers are, which language it is and what is defined.
fn harmless(words: &[String], folder: &Path, copy: &Copy) -> Vec<String> {
    // In the copy when it is there, else where it is: a header that the build wrote.
    let place = |path: &str| {
        let at = folder.join(path);
        let at = at.canonicalize().unwrap_or(at);
        let moved = at.strip_prefix(&copy.root).map(|r| copy.at(&r.to_string_lossy())).ok().filter(|p| p.exists());
        moved.unwrap_or(at).to_string_lossy().into_owned()
    };
    let mut out = Vec::new();
    let mut words = words.iter().skip(1);
    while let Some(word) = words.next() {
        let mut next = |rest: &str| if rest.is_empty() { words.next().cloned() } else { Some(rest.to_owned()) };
        if let Some(flag) = ["-isystem", "-iquote", "-idirafter", "-include", "-I"].iter().find(|f| word.starts_with(**f)) {
            if let Some(path) = next(&word[flag.len()..]) {
                out.extend([(*flag).to_owned(), place(&path)]);
            }
        } else if let Some(flag) = ["-D", "-U", "-x"].iter().find(|f| word.starts_with(**f)) {
            if let Some(value) = next(&word[2..]) {
                out.push(format!("{flag}{value}"));
            }
        } else if word.starts_with("-std=") || ["-march=", "-mtune=", "-mcpu=", "-msse", "-mavx", "-m32", "-m64"].iter().any(|f| word.starts_with(f)) || matches!(&word[..], "-pthread" | "-fPIC" | "-fno-exceptions" | "-fno-rtti" | "-fcoroutines" | "-fms-extensions" | "-fopenmp" | "-ansi") {
            out.push(word.clone());
        }
    }
    out
}

/// The words of a command, as a shell cuts them; it replaces nothing.
fn split(command: &str) -> Vec<String> {
    let (mut out, mut word, mut quote, mut open) = (Vec::new(), String::new(), None, false);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => word.push(c),
            (_, '\\') => word.extend(chars.next()),
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => (quote, open) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if open || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                open = false;
            }
            (None, c) => word.push(c),
        }
    }
    if open || !word.is_empty() {
        out.push(word);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_keeps_only_what_is_harmless() {
        let copy = Copy::new(Path::new("/nowhere")).unwrap();
        let words = split(r#"/usr/bin/c++ -DNAME=\"a\ b\" -I inc '-I/opt/x y' -fplugin=./evil.so -B. @more -o out.o -std=c++20 -mllvm -load=x -wrapper ./evil -c a.cc"#);
        assert_eq!(words[1], r#"-DNAME="a b""#);
        assert_eq!(harmless(&words, Path::new("/nowhere/build"), &copy), [r#"-DNAME="a b""#, "-I", "/nowhere/build/inc", "-I", "/opt/x y", "-std=c++20"]);
    }

    #[test]
    fn an_error_is_the_same_wherever_it_is() {
        let copy = Copy::new(Path::new("/nowhere")).unwrap();
        let at = copy.at("a/B.java");
        let said = |line| errors(&format!("{}:{line}: error: cannot find symbol\n    Foo x;\n    ^\n  symbol:   class Foo\n  location: class B\n1 error\n", at.display()), &copy);
        assert_eq!(said(3), said(40));
        assert_eq!(said(3).into_iter().collect::<Vec<_>>(), ["error: cannot find symbol, symbol:   class Foo"]);
        assert_eq!(known(BTreeSet::from(["error: package a.b does not exist".into(), "error: cannot find symbol, symbol:   class C".into()])).len(), 1);
        assert_eq!(errors("a/b.rs:3:4: error[E0596]: cannot borrow\nerror: could not compile `a` (lib)\n", &copy).into_iter().collect::<Vec<_>>(), ["error[E0596]: cannot borrow"]);
        assert_eq!(errors("src/a.ts(3,4): error TS2304: Cannot find name 'x'.\n", &copy).len(), 1);
    }

    #[test]
    fn what_would_run_the_project_waits_to_be_asked() {
        let paths = |p: &str| BTreeSet::from([p.to_owned()]);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(jobs(root, &paths("src/lib.rs"), false).unwrap_err().contains("--check auto"));
        assert_eq!(jobs(root, &paths("src/lib.rs"), true).unwrap()[0].tool, Cargo);
        assert!(jobs(root, &paths("src/a.kt"), true).unwrap_err().contains(".kt"));
        assert_eq!(findings("# shop\n./a.go:3:4: result of f call not used\n", &Copy::new(root).unwrap()), (BTreeSet::from(["result of f call not used".to_owned()]), true));
        assert!(!findings("# shop\nvet: ./a.go:3:4: undefined: x\n", &Copy::new(root).unwrap()).1);
        assert_eq!(module("ios/Sources/Shop/Cart/Price.swift").as_deref(), Some("ios/Sources/Shop"));
    }
}
