//! Which files make the project, and what is left out on purpose.
use crate::names::Names;
use sci_langs::script::{self, Asked};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

/// Larger than any file people write by hand.
pub const MAX_BYTES: u64 = 1_500_000;
/// Those of a file whose words alone are read.
const MOST_BYTES: u64 = 20_000_000;

/// Directories that hold other people's code or the output of a tool. `bin` and `obj`
/// are told apart by [`Built`].
pub(crate) const FOREIGN: &[&str] = &[
    "node_modules",
    "bower_components",
    "vendor",
    "vendored",
    "vendors",
    "third_party",
    "third-party",
    "3rdparty",
    "external",
    "externals",
    "deps",
    "site-packages",
    ".venv",
    "venv",
    "dist",
    "build",
    "out",
    "target",
    "__pycache__",
    ".git",
    ".next",
    ".nuxt",
    "Pods",
    "Carthage",
    "coverage",
];

/// Where a build of .NET or of Eclipse puts what it makes; for everybody else, the
/// scripts of the project. What git ignores is never listed.
const BUILT: [&str; 2] = ["bin", "obj"];

/// The folders `bin` and `obj` that hold what a build made, found once for each.
struct Built<'a> {
    root: &'a Path,
    known: HashMap<String, bool>,
}

impl<'a> Built<'a> {
    fn new(root: &'a Path) -> Self {
        Self { root, known: HashMap::new() }
    }

    /// Whether the build beside `folder/bin` writes there.
    fn beside(folder: &Path) -> bool {
        const PROJECTS: [&str; 7] = [".csproj", ".fsproj", ".vbproj", ".vcxproj", ".sln", ".slnx", ".sqlproj"];
        let project = |name: &str| name == ".classpath" || PROJECTS.iter().any(|e| name.ends_with(e));
        std::fs::read_dir(folder).into_iter().flatten().flatten().any(|e| e.file_name().to_str().is_some_and(project))
    }

    /// Of Gradle under Eclipse: `bin/main`, `bin/test`, beside the script of the build.
    fn gradle(folder: &Path) -> bool {
        ["build.gradle", "build.gradle.kts", "pom.xml"].iter().any(|n| folder.join(n).exists())
    }

    fn holds(&mut self, path: &str) -> bool {
        let mut at = 0;
        let folders = path.rfind('/').map_or("", |end| &path[..end]);
        folders.split('/').any(|name| {
            let (start, end) = (at, at + name.len());
            at = end + 1;
            if !BUILT.contains(&name) {
                return false;
            }
            let under = path[end..].trim_start_matches('/').split('/').next().unwrap_or("");
            let java = name == "bin" && ["main", "test", "default"].contains(&under);
            let (root, around) = (self.root, &path[..start]);
            *self.known.entry(path[..end + if java { 1 + under.len() } else { 0 }].to_owned()).or_insert_with(|| {
                let folder = root.join(around);
                Self::beside(&folder) || java && Self::gradle(&folder)
            })
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    /// When its content or its permissions last changed, in nanoseconds: the
    /// time set by the system, that no tool can put back.
    pub modified: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Skipped {
    Vendored,
    Generated,
    TooLarge,
    NotText,
    Gone,
    /// A link, a pipe, a device.
    NotAFile,
    /// The system refuses: permissions, or a failing disk.
    Unreadable,
    /// A reader of ours fell on it.
    Failed,
}

impl Skipped {
    pub fn word(self) -> &'static str {
        match self {
            Self::Vendored => "other people's code",
            Self::Generated => "written by a tool",
            Self::TooLarge => "too large",
            Self::NotText => "not code",
            Self::Gone => "listed by git, not there",
            Self::NotAFile => "links and pipes",
            Self::Unreadable => "refused by the system",
            Self::Failed => "sci failed on it, please report it",
        }
    }
}

/// Two writes closer than this may carry the same time.
const TICK: u64 = 20_000_000;

impl Entry {
    /// The time to compare with later; 0, which no file has, when it could
    /// change again without its time moving.
    pub fn settled(&self) -> u64 {
        settled(self.modified).unwrap_or(0)
    }
}

/// `None` for a time so close that something could change again without it moving.
pub fn settled(time: u64) -> Option<u64> {
    let now = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos() as u64);
    (time.saturating_add(TICK) <= now).then_some(time)
}

/// When the content of a file, the names in a directory or their permissions
/// last changed.
pub fn changed(meta: &Metadata) -> u64 {
    (meta.ctime() as u64).wrapping_mul(1_000_000_000).wrapping_add(meta.ctime_nsec() as u64)
}

fn why(error: &io::Error) -> Skipped {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Skipped::Gone,
        // What opening a link with `O_NOFOLLOW` gives.
        _ if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => Skipped::NotAFile,
        _ => Skipped::Unreadable,
    }
}

/// Only a plain file of a size people write.
fn check(meta: &Metadata) -> Result<(), Skipped> {
    match (meta.is_file(), meta.len() > MAX_BYTES) {
        (false, _) => Err(Skipped::NotAFile),
        (_, true) => Err(Skipped::TooLarge),
        _ => Ok(()),
    }
}

pub fn entry(root: &Path, path: String) -> Result<Entry, Skipped> {
    let meta = std::fs::symlink_metadata(root.join(&path)).map_err(|e| why(&e))?;
    check(&meta)?;
    Ok(Entry { path, modified: changed(&meta), bytes: meta.len() })
}

fn open(path: &Path) -> Result<(File, Metadata), Skipped> {
    let (file, meta) = opened(path)?;
    check(&meta)?;
    Ok((file, meta))
}

fn opened(path: &Path) -> Result<(File, Metadata), Skipped> {
    let flags = (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32;
    let file: File = OpenOptions::new().read(true).custom_flags(flags).open(path).map_err(|e| why(&e))?;
    let meta = file.metadata().map_err(|e| why(&e))?;
    Ok((file, meta))
}

/// Everything in a file, if it is one: it may have become a pipe since it was
/// listed, or still be growing.
pub fn read(path: &Path) -> Result<Vec<u8>, Skipped> {
    let (file, meta) = open(path)?;
    let mut out = Vec::with_capacity(meta.len() as usize + 1);
    file.take(MAX_BYTES + 1).read_to_end(&mut out).map_err(|e| why(&e))?;
    if out.len() as u64 > MAX_BYTES { Err(Skipped::TooLarge) } else { Ok(out) }
}

/// The text of a file of code too large to be read as code, for its words. Not of one written by a tool: its lines are too long.
pub fn large(path: &Path) -> Result<String, Skipped> {
    let (file, _) = opened(path)?;
    let mut out = Vec::new();
    file.take(MOST_BYTES + 1).read_to_end(&mut out).map_err(|e| why(&e))?;
    let lines = out.iter().filter(|b| **b == b'\n').count() + 1;
    if out.len() as u64 > MOST_BYTES || out.len() / lines > 200 { Err(Skipped::TooLarge) } else { Ok(String::from_utf8_lossy(&spaced(&out)).into_owned()) }
}

/// Whether bytes are binary by their NULs: more than one in a thousand
/// bytes, or more than a fifth of the file, a single stray aside. A stray
/// NUL in otherwise text stops nothing: in [`spaced`] it is a space, one
/// byte for one, so every place stays where it was.
pub fn binary(bytes: &[u8]) -> bool {
    let nuls = bytes.iter().filter(|b| **b == 0).count();
    nuls > (bytes.len() / 1000).max(1) || nuls * 5 > bytes.len()
}

/// `bytes` with each NUL a space.
pub fn spaced(bytes: &[u8]) -> Cow<'_, [u8]> {
    if bytes.contains(&0) {
        Cow::Owned(bytes.iter().map(|b| if *b == 0 { b' ' } else { *b }).collect())
    } else {
        Cow::Borrowed(bytes)
    }
}

/// The text of a file, as the index has it: a byte that is not UTF-8 (an accent
/// of an older encoding, a letter cut in two) is one unknown letter, and the
/// rest is read. Not to be written back, for that byte would be lost.
pub fn text(path: &Path) -> Result<String, Skipped> {
    let bytes = read(path)?;
    if binary(&bytes) {
        return Err(Skipped::NotText);
    }
    let spaced = spaced(&bytes);
    Ok(String::from_utf8(spaced.into_owned()).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

fn ask(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    let out = Command::new("git").arg("-C").arg(root).args(args).env("LC_ALL", "C").output().ok()?;
    out.status.success().then_some(out)
}

pub fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    ask(root, args).map(|out| out.stdout)
}

/// What a file held at `base`, `None` when it was not there. An error when git knows of it and does not give it: a
/// clone without its old files asks the network for each, and that may fail.
pub fn at(root: &Path, base: &str, path: &str) -> io::Result<Option<Vec<u8>>> {
    for _ in 0..3 {
        if let Some(text) = git(root, &["show", &format!("{base}:./{path}")]) {
            return Ok(Some(text));
        }
        if git(root, &["--literal-pathspecs", "ls-tree", "-z", base, "--", path]).is_some_and(|names| names.is_empty()) {
            return Ok(None);
        }
    }
    Err(io::Error::other(format!("git does not give {path} as it was at {base}")))
}

/// Ends of files that are not text worth opening: pictures, fonts, media,
/// archives and made binaries.
const BINARY_ENDS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "icns", "bmp", "tiff", "psd", "mp3", "mp4", "wav", "ogg", "webm", "mov", "ttf", "otf",
    "woff", "woff2", "eot", "pdf", "zip", "gz", "tgz", "xz", "zst", "7z", "jar", "so", "dll", "dylib", "exe", "bin", "a", "o", "wasm", "sqlite", "db",
    "keystore", "onnx", "pt", "npy", "parquet", "pickle",
];

/// Ends that are plainly not code: documents, data and lock files, and
/// schemas, which sci reads as tables rather than as code. A file ending
/// in one of these is never counted as code that sci does not read.
const DATA_ENDS: &[&str] = &[
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "epub", "pages", "numbers", "key", "md", "markdown", "txt", "rst", "adoc",
    "asciidoc", "tex", "org", "json", "jsonl", "yaml", "yml", "toml", "xml", "csv", "tsv", "log", "map", "po", "pot", "xlf", "xliff", "resx",
    "strings", "stringsdict", "xcstrings", "pbxproj", "iml", "arb", "svg", "heic", "heif", "tif", "tar", "bz2", "rar", "cab", "dmg", "iso", "img",
    "deb", "rpm", "apk", "ipa", "m4a", "m4v", "avi", "mkv", "flac", "opus", "aac", "3gp", "wmv", "flv", "snap", "golden", "expected", "stdout",
    "stderr", "lock", "lockfile", "lockb", "sql", "prisma",
];

fn file_end(path: &str) -> &str {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.').map_or("", |(_, e)| e)
}

/// Whether `path` ends in an end that holds no text worth opening.
pub fn opaque(path: &str) -> bool {
    BINARY_ENDS.contains(&file_end(path).to_ascii_lowercase().as_str())
}

/// The end of a file that sci does not read and whose end it does not know,
/// as told (`.paco`); `None` for a language it reads or knows, a manifest,
/// a page, and every end that is plainly not code.
pub fn unknown_end(path: &str) -> Option<String> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (stem, end) = file.rsplit_once('.')?;
    if stem.is_empty() || end.is_empty() {
        return None;
    }
    if sci_langs::may_read(path) || sci_langs::is_page(path) || script::other(path).is_some() || manifest(path) {
        return None;
    }
    let end = end.to_ascii_lowercase();
    if opaque(path) || DATA_ENDS.contains(&end.as_str()) || file.to_ascii_lowercase() == "go.sum" {
        return None;
    }
    Some(format!(".{end}"))
}

/// Counts unknown ends into `other`, when there are at least five of them
/// or they are at least a tenth of the files that look like code (`code_like`).
pub fn add_unknown(other: &mut BTreeMap<String, usize>, ends: impl Iterator<Item = String>, code_like: usize) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for end in ends {
        *counts.entry(end).or_default() += 1;
    }
    for (end, n) in counts {
        if n >= 5 || (code_like > 0 && n * 10 >= code_like) {
            *other.entry(end).or_default() += n;
        }
    }
}

/// Whether the start of a file is text, by its NULs.
fn text_start(path: &Path) -> bool {
    let Ok((file, _)) = opened(path) else { return false };
    let mut buf = Vec::new();
    file.take(8192).read_to_end(&mut buf).is_ok() && !binary(&buf)
}

/// What [`list`] finds.
pub struct Listed {
    pub files: Vec<Entry>,
    /// What is left out, and why.
    pub skipped: BTreeMap<Skipped, Vec<String>>,
    /// Files of code in languages that nothing here reads.
    pub other: BTreeMap<String, usize>,
}

/// Source files below `root`, in order: what git tracks or could track, else
/// what is there. `memory`: the list of last time.
pub fn list(root: &Path, memory: &Path) -> io::Result<Listed> {
    let mut skipped = BTreeMap::<Skipped, Vec<String>>::new();
    let mut names = match Names::load(root, memory).or_else(|| ask_git(root, memory)) {
        // Ignored by the repository around it: git lists nothing, and that is not an empty folder.
        Some(known) if known.names.is_empty() && git(root, &["check-ignore", "-q", "."]).is_some() => walk(root, &mut skipped)?,
        Some(known) => {
            if !known.closed.is_empty() {
                skipped.insert(Skipped::Unreadable, known.closed);
            }
            known.names
        }
        None => walk(root, &mut skipped)?,
    };
    let mut built = Built::new(root);
    let mut other = BTreeMap::<String, usize>::new();
    names.retain(|path| match script::other(path) {
        // Of these only how many there are is told.
        Some(lang) => {
            if !agents(path) && !vendored(path) && !built.holds(path) {
                *other.entry(lang.to_owned()).or_default() += 1;
            }
            false
        }
        None if wanted(path) => true,
        // An end sci does not know: told only when there are enough of
        // them, and only when the file is text (see below).
        None => unknown_end(path).is_some() && !agents(path) && !vendored(path) && !built.holds(path),
    });
    names.sort_unstable();
    names.dedup();
    let foreign: Vec<bool> = names.iter().map(|path| vendored(path) || built.holds(path)).collect();
    let numbers: Vec<usize> = (0..names.len()).collect();
    enum Found {
        File(Entry),
        Left(Skipped),
        Other(&'static str),
        Unknown(String),
        Text,
    }
    let found = crate::parallel(&numbers, |n| {
        let path = &names[*n];
        if let Some(end) = unknown_end(path) {
            return if text_start(&root.join(path)) { Found::Unknown(end) } else { Found::Text };
        }
        // A licence, a list: nothing to say of what never was code.
        let unsure = sci_langs::unsure(path) && !manifest(path);
        if unsure {
            match first_line(&root.join(path)).as_deref().and_then(script::asked) {
                Some(Asked::Read(_)) => {}
                Some(Asked::Other(lang)) if !foreign[*n] => return Found::Other(lang),
                _ => return Found::Text,
            }
        }
        match if foreign[*n] { Err(Skipped::Vendored) } else { entry(root, path.clone()) } {
            Ok(entry) => Found::File(entry),
            Err(why) => Found::Left(why),
        }
    });
    let mut files = Vec::with_capacity(names.len());
    let mut unknown: Vec<String> = Vec::new();
    for (path, found) in names.into_iter().zip(found) {
        match found {
            Found::File(entry) => files.push(entry),
            // A name that is not text was made lossy on the way here, so the
            // file is there but no path here can name it: not read, and said.
            // The letter may also stand in a true name: then the file is there.
            Found::Left(why) => {
                let why = if why == Skipped::Gone && path.contains('\u{fffd}') && std::fs::symlink_metadata(root.join(&path)).is_err() { Skipped::Unreadable } else { why };
                skipped.entry(why).or_default().push(path);
            }
            Found::Other(lang) => *other.entry(lang.to_owned()).or_default() += 1,
            Found::Unknown(end) => unknown.push(end),
            Found::Text => {}
        }
    }
    let code_like = files.len() + other.values().sum::<usize>();
    add_unknown(&mut other, unknown.into_iter(), code_like);
    Ok(Listed { files, skipped, other })
}

/// Paths told of each kind of file that is not read; the count tells the rest.
const NAMED: usize = 3;

/// `12 files in Dart, QML; too large: bin/all; read in part, for a fault or a form that sci does not know: a.py;
/// too long to be read whole (limit: 5 s): b.py`: what no answer knows, the language
/// with most of it first. `broken`: see [`crate::broken::unsound`]. `limited`: files the fuel stopped, with the limit.
pub fn unread<'a>(other: &BTreeMap<String, usize>, skipped: &'a BTreeMap<Skipped, Vec<String>>, broken: impl Iterator<Item = &'a str>, limited: impl Iterator<Item = (&'a str, &'a str)>) -> Option<String> {
    let told = |why: &str, paths: Vec<&str>| {
        let more = if paths.len() > NAMED { format!(" and {} more", paths.len() - NAMED) } else { String::new() };
        (!paths.is_empty()).then(|| format!("{why}: {}{more}", paths[..paths.len().min(NAMED)].join(", ")))
    };
    let mut out: Vec<String> = languages(other).into_iter().collect();
    for (why, paths) in skipped {
        let paths = paths.iter().map(String::as_str);
        out.extend(match why {
            Skipped::TooLarge | Skipped::Unreadable | Skipped::Failed => told(why.word(), paths.collect()),
            // `.ts` is a film too, and a page without a script has nothing to read.
            Skipped::NotText => told("not text", paths.filter(|p| !p.ends_with(".ts") && !sci_langs::is_page(p) && sci_langs::lang_of(p, "").is_some()).collect()),
            _ => None,
        });
    }
    out.extend(told("read in part, for a fault or a form that sci does not know", broken.collect()));
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for (path, limit) in limited {
        match groups.iter_mut().find(|(l, _)| *l == limit) {
            Some((_, paths)) => paths.push(path),
            None => groups.push((limit, vec![path])),
        }
    }
    for (limit, paths) in groups {
        out.extend(told(&format!("too long to be read whole (limit: {limit})"), paths));
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// Whether a file that could not be read would be a part of an answer: code of this project, by its name or its first line.
pub fn code(root: &Path, path: &str) -> bool {
    let named = !manifest(path) && (sci_langs::may_read(path) || sci_langs::unsure(path) && matches!(first_line(&root.join(path)).as_deref().and_then(script::asked), Some(Asked::Read(_))));
    named && wanted(path) && !foreign(root, path)
}

fn languages(other: &BTreeMap<String, usize>) -> Option<String> {
    let count: usize = other.values().sum();
    let mut langs: Vec<(&str, usize)> = other.iter().map(|(lang, n)| (lang.as_str(), *n)).collect();
    langs.sort_by_key(|l| std::cmp::Reverse(l.1));
    let names: Vec<&str> = langs.into_iter().map(|l| l.0).collect();
    (count > 0).then(|| format!("{count} file{} in {}", if count > 1 { "s" } else { "" }, names.join(", ")))
}

/// Enough of a file to know what runs it.
fn first_line(path: &Path) -> Option<String> {
    let mut start = Vec::with_capacity(200);
    // Of any size: one too large is said to be.
    let (file, meta) = opened(path).ok()?;
    meta.is_file().then_some(file)?.take(200).read_to_end(&mut start).ok()?;
    start.starts_with(b"#!").then(|| String::from_utf8_lossy(&start).into_owned())
}

/// Files below `root` whose name `keep` wants, that no language of ours reads.
pub fn named(root: &Path, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let listed = ask(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"]);
    let mut names: Vec<String> = match listed {
        Some(out) => out.stdout.split(|b| *b == 0).filter(|n| !n.is_empty()).map(|n| String::from_utf8_lossy(n).into_owned()).collect(),
        None => walk(root, &mut BTreeMap::new()).unwrap_or_default(),
    };
    let mut built = Built::new(root);
    names.retain(|n| keep(n) && !vendored(n) && !built.holds(n));
    names.sort_unstable();
    names
}

/// What agents are told and given, not the project.
fn agents(path: &str) -> bool {
    const AGENTS: [&str; 8] = [".agents", ".agent", ".claude", ".codex", ".cursor", ".gemini", ".opencode", ".windsurf"];
    path.split('/').any(|part| AGENTS.contains(&part))
}

fn manifest(path: &str) -> bool {
    sci_resolve::is_manifest(path.rsplit('/').next().unwrap_or(path))
}

/// Source, what may be a script, or what names the modules of a project.
fn wanted(path: &str) -> bool {
    !agents(path) && (sci_langs::may_read(path) || sci_langs::unsure(path) || manifest(path))
}

/// Whether the index would leave out this text at this path: what agents are told, a dependency, or written by a tool.
pub fn left_out(root: &Path, path: &str, text: &str) -> bool {
    !wanted(path) || foreign(root, path) || generated(text)
}

/// Whether a path is this file, or in this folder; every path is in the top one, ``.
pub fn below(path: &str, folder: &str) -> bool {
    folder.is_empty() || path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether one of its folders is one where the code of others is kept.
pub fn vendored(path: &str) -> bool {
    path.split('/').rev().skip(1).any(|d| FOREIGN.contains(&d))
}

/// The folder holding other people's code that `path` stands in, itself included.
pub fn vendored_folder(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let at = parts[..parts.len().saturating_sub(1)].iter().position(|d| FOREIGN.contains(d))?;
    Some(parts[..=at].join("/"))
}

/// Whether one of its folders holds the code of others, or what a tool wrote.
pub fn foreign(root: &Path, path: &str) -> bool {
    vendored(path) || Built::new(root).holds(path)
}

fn ask_git(root: &Path, memory: &Path) -> Option<Names> {
    let before = Names::before(root);
    let listing = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"];
    let out = ask(root, &listing)?;
    // Folders that git may not enter are only in its complaints.
    let folder = |line: &str| Some(line.split_once("could not open directory '")?.1.split_once('\'')?.0.to_owned());
    let closed = String::from_utf8_lossy(&out.stderr).lines().filter_map(folder).collect();
    // A name that is not text matches no file below: it is reported gone.
    let names = out.stdout.split(|b| *b == 0).filter(|n| !n.is_empty());
    let names = names
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .filter(|n| wanted(n) || script::other(n).is_some() || unknown_end(n).is_some())
        .collect();
    let known = before.is_some();
    let mut out = before.unwrap_or_default();
    (out.names, out.closed) = (names, closed);
    if known {
        out.save(memory);
    }
    Some(out)
}

fn walk(root: &Path, skipped: &mut BTreeMap<Skipped, Vec<String>>) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![(String::new(), std::fs::read_dir(root)?)];
    let mut built = Built::new(root);
    while let Some((folder, entries)) = stack.pop() {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{folder}{name}");
            // Links are not followed: the same file twice, or for ever.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                out.push(path);
            } else if FOREIGN.contains(&name.as_str()) || name.starts_with('.') && name != ".github" || built.holds(&format!("{path}/")) {
                skipped.entry(Skipped::Vendored).or_default().push(path);
            } else {
                match std::fs::read_dir(entry.path()) {
                    Ok(entries) => stack.push((path + "/", entries)),
                    Err(e) => skipped.entry(why(&e)).or_default().push(path),
                }
            }
        }
    }
    Ok(out)
}

/// Files of the project that `wanted` keeps, in order, whether a reader of code
/// knows them or not: its data and its scripts.
pub fn others(root: &Path, wanted: impl Fn(&str) -> bool) -> Vec<String> {
    let listed = ask(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"]);
    let mut names = match listed {
        Some(out) => out.stdout.split(|b| *b == 0).map(|n| String::from_utf8_lossy(n).into_owned()).collect(),
        None => walk(root, &mut BTreeMap::new()).unwrap_or_default(),
    };
    let mut built = Built::new(root);
    names.retain(|path| wanted(path) && !vendored(path) && !built.holds(path));
    names.sort_unstable();
    names.dedup();
    names
}

/// Written by a tool: nobody will merge it by hand.
pub fn generated(source: &str) -> bool {
    // The first lines, and all of the comment they belong to: a licence often
    // comes before the mark.
    let comment = |line: &str| {
        let line = line.trim_start();
        line.is_empty()
            || ["//", "/*", "*", "#", "--", "<?php", "\"\"\"", "'use", "\"use"]
                .iter()
                .any(|m| line.starts_with(m))
    };
    let says = source
        .lines()
        .take(120)
        .enumerate()
        // The header a generator writes sits in one of its strings.
        .take_while(|(i, line)| comment(line) || *i < 12 && line.matches('`').count() % 2 == 0)
        .any(|(_, line)| sci_dup::record::by_a_tool(line));
    let page = source.trim_start().starts_with('<') && {
        let head = source.get(..3000).unwrap_or(source).to_lowercase();
        ["name=\"generator\"", "name=generator", "<!-- generated by", "<!-- this file was generated"].iter().any(|m| head.contains(m))
    };
    // What rollup, webpack, browserify and emscripten write around the sources of a project.
    let start: String = source.chars().take(3000).filter(|c| !c.is_whitespace()).collect();
    let bundled = ["(function(global,factory){", "/******/", "__webpack_require__", "(function(f){if(typeofexports", "require=(function", "//include:shell.js"].iter().any(|m| start.contains(m));
    // The glue Emscripten writes around its runtime.
    let emscripten = source.lines().take(120).any(|line| line.contains("var Module = typeof Module") || line.contains("This code implements the `-s"));
    says || page || bundled || emscripten || minified(source)
}

/// Minified: hundreds of characters on every line.
pub fn minified(source: &str) -> bool {
    let lines = source.lines().count().max(1);
    source.len() > 20_000 && source.len() / lines > 300
}

#[cfg(test)]
mod tests {
    use super::{generated, minified, unread, Skipped};
    use std::collections::BTreeMap;

    #[test]
    fn a_limit_is_not_told_as_a_fault() {
        let said = unread(
            &BTreeMap::new(),
            &BTreeMap::<Skipped, Vec<String>>::new(),
            ["a.py"].into_iter(),
            [("b.py", "5 s"), ("c.py", "5 s"), ("d.py", "270000 steps")].into_iter(),
        );
        assert_eq!(
            said.as_deref(),
            Some("read in part, for a fault or a form that sci does not know: a.py; too long to be read whole (limit: 5 s): b.py, c.py; too long to be read whole (limit: 270000 steps): d.py")
        );
    }

    #[test]
    fn a_licence_does_not_hide_the_mark_of_a_generator() {
        let licence = "// Copyright\n".repeat(30);
        assert!(generated(&format!("{licence}\n// Code generated by protoc-gen-go. DO NOT EDIT.\npackage a\n")));
        assert!(generated("<?php\n\n// File generated from our OpenAPI spec\n"));
        assert!(generated("/* a 1.2 */\n(function (global, factory) {\n  typeof exports === 'object' && typeof module !== 'undefined' ? factory(exports) :\n"));
        assert!(generated("\nvar createRuntime = (() => {\n  return (\nasync function(moduleArg = {}) {\n\n// include: shell.js\n// The Module object\n"));
        assert!(!generated("import a from 'a';\nconst banner = `/**\n * DO NOT EDIT THIS FILE\n */`;\n"));
        assert!(generated("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"generator\" content=\"Tool 1\">\n"));
        assert!(!generated("(function (root, factory) {\n  if (typeof define === 'function') define([], factory);\n"));
        assert!(generated("# This file is auto-generated from the current state of the database.\nA.b\n"));
        assert!(!generated("/// The verbs of the program: the help and the errors\n/// are generated from it.\nclass A {}\n"));
        assert!(!generated("/*\n * Frozen baseline from v1. Do not edit these; they are the baseline.\n */\nfun scoreItem() {}\n"));
        assert!(generated("// Generated by sync.py from ranges.py. Do not edit.\ntable = 1\n"));
        let code = "x = 1\n".repeat(30);
        assert!(!generated(&format!("{licence}{code}# Code generated by hand\n")));
    }

    #[test]
    fn a_bundle_of_long_lines_is_minified() {
        let bundle = ("a(b);".repeat(500) + "\n").repeat(20);
        assert!(minified(&bundle));
        assert!(generated(&bundle));
        assert!(!minified(&"x = 1\n".repeat(30)));
        assert!(!minified(&"short();\n".repeat(100)));
    }

    #[test]
    fn emscripten_glue_is_generated() {
        assert!(generated("var Module = typeof Module != \"undefined\" ? Module : {};\n"));
        assert!(generated("// This code implements the `-sMODULARIZE` settings\nvar x = 1;\n"));
        // A project's own reader of a module's memory is not that glue.
        assert!(!generated("const bytes = Module.HEAPU8.subarray(at, at + size);\n"));
        assert!(!generated("const module_ = loadModule();\nmodule_.run();\n"));
    }
}
