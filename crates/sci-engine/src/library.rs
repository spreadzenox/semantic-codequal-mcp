//! Libraries: what a project calls and does not contain.
//!
//! `packs/*.pack` hold the declarations of the standard libraries and of common
//! packages, as text: one group of files per package, compressed apart. Those a
//! project uses are read by the same adapters as its own files, once: what was
//! read is kept in the cache of the user.
use crate::record::VERSION;
use sci_resolve::unit::{ClassDecl, FnDecl, Owner, Unit};
use sci_uast::Lang;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use zstd::dict::{DecoderDictionary, EncoderDictionary};

/// Larger than any group we make: a damaged one must not take the memory.
const LARGEST: usize = 256 << 20;

/// From a package to those that define what it hands on: `ratatui`,
/// `ratatui_widgets`, `ratatui_core`. Further ones changed no answer.
const DEEP: usize = 2;

#[derive(Clone, Copy)]
enum Take {
    /// Always there.
    All,
    /// One group, for those who name it so.
    As(&'static str),
    /// One group per entry of the directory, for those who name it.
    Each,
}

/// A pack: its languages, and what it takes of the directories that the
/// scripts of `packs/` write.
struct Layout {
    name: &'static str,
    langs: &'static [Lang],
    parts: &'static [(&'static str, &'static str, Take)],
}

pub const NAMES: [&str; 10] = ["python", "typescript", "go", "rust", "c", "csharp", "java", "ruby", "php", "swift"];

const LAYOUTS: &[Layout] = &[
    Layout {
        name: "python",
        langs: &[Lang::Python],
        parts: &[("python/stdlib", "", Take::All), ("python/packages", "", Take::Each)],
    },
    Layout {
        name: "typescript",
        langs: &[Lang::TypeScript, Lang::JavaScript],
        parts: &[("typescript", "lib", Take::All), ("typescript", "node", Take::All), ("typescript", "npm", Take::Each)],
    },
    Layout { name: "go", langs: &[Lang::Go], parts: &[("go", "", Take::All)] },
    Layout {
        name: "rust",
        langs: &[Lang::Rust],
        parts: &[("rust/std", "", Take::All), ("rust/crates", "", Take::Each)],
    },
    Layout {
        name: "c",
        langs: &[Lang::C, Lang::Cpp],
        parts: &[("c/posix", "", Take::All), ("c/cxx", "", Take::As("c++"))],
    },
    Layout {
        name: "csharp",
        langs: &[Lang::CSharp],
        parts: &[
            ("csharp/std", "", Take::As("net10")),
            ("csharp/std8", "", Take::As("net8")),
            ("csharp/packages", "", Take::Each),
        ],
    },
    Layout {
        name: "java",
        langs: &[Lang::Java, Lang::Kotlin],
        parts: &[("java", "jdk", Take::All), ("java", "android", Take::As("android")), ("kotlin", "", Take::As("kotlin")), ("jvm/packages", "", Take::Each)],
    },
    Layout {
        name: "ruby",
        langs: &[Lang::Ruby],
        parts: &[("ruby", "core", Take::All), ("ruby", "stdlib", Take::All), ("ruby", "gems", Take::Each)],
    },
    Layout {
        name: "php",
        langs: &[Lang::Php],
        parts: &[("php", "", Take::All), ("php-testing", "", Take::Each), ("php-laravel", "", Take::Each)],
    },
    Layout {
        name: "swift",
        langs: &[Lang::Swift],
        parts: &[("swift/std", "", Take::All), ("swift/frameworks", "", Take::Each)],
    },
];

#[cfg(feature = "all-languages")]
const SHIPPED: &[&[u8]] = &[
    include_bytes!("../packs/python.pack"),
    include_bytes!("../packs/typescript.pack"),
    include_bytes!("../packs/go.pack"),
    include_bytes!("../packs/rust.pack"),
    include_bytes!("../packs/c.pack"),
    include_bytes!("../packs/csharp.pack"),
    include_bytes!("../packs/java.pack"),
    include_bytes!("../packs/ruby.pack"),
    include_bytes!("../packs/php.pack"),
    include_bytes!("../packs/swift.pack"),
];
#[cfg(not(feature = "all-languages"))]
const SHIPPED: &[&[u8]] = &[include_bytes!("../packs/python.pack")];

#[derive(Serialize, Deserialize)]
struct Group {
    name: String,
    /// Any of these names asks for it; none when it is always there.
    marks: Vec<String>,
    /// Groups its own declarations name.
    needs: Vec<u32>,
    start: u32,
    end: u32,
}

/// Path and text of each file.
pub type Files = Vec<(String, String)>;

/// The libraries of one or two languages.
pub struct Pack {
    langs: Vec<Lang>,
    groups: Vec<Group>,
    /// The group whose text the others are compressed against: the standard
    /// library. That of .NET 8 is hardly more than its difference with .NET 10.
    base: u32,
    blocks: Cow<'static, [u8]>,
}

/// Those of this binary.
pub fn shipped() -> Vec<Pack> {
    SHIPPED.iter().filter_map(|bytes| Pack::open(bytes)).collect()
}

/// `a.b/c` asks for `a.b/c`, `a.b` and `a`.
fn prefixes(name: &str) -> impl Iterator<Item = &str> {
    let cuts = name.char_indices().filter(|(i, c)| *i > 0 && matches!(c, '.' | '/' | '\\' | ':'));
    cuts.map(|(i, _)| &name[..i]).chain([name]).collect::<Vec<_>>().into_iter().rev()
}

impl Pack {
    fn open(bytes: &'static [u8]) -> Option<Self> {
        let (size, rest) = bytes.split_first_chunk::<4>()?;
        let (sum, rest) = rest.split_first_chunk::<32>()?;
        let (head, blocks) = rest.split_at_checked(u32::from_le_bytes(*size) as usize)?;
        if blake3::hash(head) != *sum {
            return None;
        }
        let head = zstd::bulk::decompress(head, LARGEST).ok()?;
        let (langs, groups, base) = postcard::from_bytes(&head).ok()?;
        Some(Self { langs, groups, base, blocks: Cow::Borrowed(blocks) })
    }

    /// How many packages, and the languages that use them.
    pub fn about(&self) -> (usize, &[Lang]) {
        (self.groups.len(), &self.langs)
    }

    /// Path and text of every file.
    pub fn texts(&self) -> Files {
        let base = OnceLock::new();
        (0..self.groups.len()).filter_map(|g| self.files(g, &base)).flatten().collect()
    }

    pub fn bytes(&self) -> Vec<u8> {
        let head = postcard::to_stdvec(&(&self.langs, &self.groups, self.base)).expect("plain data");
        let head = zstd::bulk::compress(&head, 19).expect("in memory");
        [&(head.len() as u32).to_le_bytes()[..], blake3::hash(&head).as_bytes(), &head, &self.blocks].concat()
    }

    /// The pack `name`, from the declarations below `stubs`.
    pub fn build(stubs: &Path, name: &str) -> Option<Self> {
        let layout = LAYOUTS.iter().find(|l| l.name == name)?;
        let mut groups: Vec<(Group, Files)> = Vec::new();
        let mut needs: HashMap<String, Vec<String>> = HashMap::new();
        for (root, part, take) in layout.parts {
            let (root, start) = (stubs.join(root), groups.len());
            let within = if part.is_empty() { String::new() } else { format!("{part}/") };
            // What a package needs, when its declarations do not say it.
            for line in std::fs::read_to_string(root.join(part).join("DEPS")).unwrap_or_default().lines() {
                if let Some((one, others)) = line.split_once(':') {
                    needs.insert(one.into(), others.split_whitespace().map(str::to_owned).collect());
                }
            }
            let mut paths = Vec::new();
            below(&root.join(part), &mut paths);
            let mut paths: Vec<String> =
                paths.iter().filter_map(|p| Some(p.strip_prefix(&root).ok()?.to_str()?.replace('\\', "/"))).collect();
            paths.sort();
            for path in paths.into_iter().filter(|p| readable(p)) {
                let (name, marks) = match take {
                    Take::All => (*part, vec![]),
                    Take::As(name) => (*name, vec![(*name).to_owned()]),
                    Take::Each => {
                        let inside = &path[within.len()..];
                        let scope = usize::from(inside.starts_with('@'));
                        let name = inside.match_indices('/').nth(scope).map_or(inside, |(i, _)| &inside[..i]);
                        let name = name.split('.').next().filter(|_| name == inside).unwrap_or(name);
                        let mut marks = vec![name.to_owned()];
                        if layout.name == "typescript" {
                            marks.push(format!("@types/{name}"));
                        }
                        (name, marks)
                    }
                };
                let text = String::from_utf8_lossy(&std::fs::read(root.join(&path)).ok()?).into_owned();
                if groups[start..].last().is_none_or(|g| g.0.name != name) {
                    let group = Group { name: name.into(), marks, needs: vec![], start: 0, end: 0 };
                    groups.push((group, Files::new()));
                }
                groups.last_mut().expect("just made").1.push((path, text));
            }
        }
        // `rspec` has nothing of its own, and asks for three others.
        let there: HashSet<&str> = groups.iter().map(|g| &*g.0.name).collect();
        let empty: Vec<String> = needs.keys().filter(|n| !there.contains(n.as_str())).cloned().collect();
        for name in empty {
            groups.push((Group { marks: vec![name.clone()], name, needs: vec![], start: 0, end: 0 }, Files::new()));
        }
        if groups.is_empty() {
            return None;
        }
        groups.sort_by(|a, b| (!a.0.marks.is_empty(), &a.0.name).cmp(&(!b.0.marks.is_empty(), &b.0.name)));
        let spaces = matches!(layout.name, "csharp" | "java" | "php");
        let units: Vec<Vec<Unit>> = each(groups.len(), |i| parse(&groups[i].1));
        let general = |g: &Group| g.marks.is_empty() || g.marks == ["net10"] || g.marks == ["net8"];
        if spaces {
            // Asked for by the namespaces that nobody else has.
            let named = |i: usize| units[i].iter().flat_map(|u| u.namespaces()).collect::<HashSet<&str>>();
            let known: HashSet<&str> = (0..groups.len()).filter(|i| general(&groups[*i].0)).flat_map(named).collect();
            for i in 0..groups.len() {
                if !general(&groups[i].0) {
                    let mut own: Vec<String> = named(i).difference(&known).map(|s| (*s).to_owned()).collect();
                    own.sort();
                    groups[i].0.marks.extend(own);
                }
            }
        }
        if groups.is_empty() {
            return None;
        }
        let marks = marks(groups.iter().map(|g| &g.0));
        let needed: Vec<Vec<u32>> = each(groups.len(), |i| {
            let word = |c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '\\');
            let text = groups[i].1.iter().filter(|_| spaces).flat_map(|f| f.1.split(word));
            let text = text.map(|w| w.trim_start_matches('\\')).filter(|w| w.contains(['.', '\\']));
            let text: HashSet<String> = text.map(|w| w.replace('\\', ".")).collect();
            let uses = units[i].iter().flat_map(|u| &u.uses).map(|n| &**n);
            let said = needs.get(&groups[i].0.name).into_iter().flatten().map(String::as_str);
            let names = text.iter().map(String::as_str).chain(uses).chain(said);
            let mut out: Vec<u32> = names.flat_map(|n| asked(&marks, n)).filter(|g| *g != i as u32).collect();
            out.sort_unstable();
            out.dedup();
            out
        });
        let mut blocks = Vec::new();
        let texts: Vec<Vec<u8>> = each(groups.len(), |i| postcard::to_stdvec(&groups[i].1).expect("plain data"));
        let general = (0..groups.len()).filter(|i| general(&groups[*i].0) && groups[*i].0.name != "net8");
        let base = general.max_by_key(|i| texts[*i].len()).unwrap_or(0);
        let dictionary = EncoderDictionary::copy(&texts[base], 22);
        let packed = each(groups.len(), |i| {
            if i == base {
                return zstd::bulk::compress(&texts[i], 22).expect("in memory");
            }
            let mut packer = zstd::bulk::Compressor::with_prepared_dictionary(&dictionary).expect("in memory");
            packer.compress(&texts[i]).expect("in memory")
        });
        let mut out = Vec::new();
        for (((mut group, _), needs), block) in groups.into_iter().zip(needed).zip(packed) {
            group.needs = needs;
            group.start = blocks.len() as u32;
            blocks.extend(block);
            group.end = blocks.len() as u32;
            out.push(group);
        }
        Some(Self { langs: layout.langs.to_vec(), groups: out, base: base as u32, blocks: blocks.into() })
    }

    /// The groups that a project uses, and those that they use.
    fn chosen(&self, units: &[Unit], installed: &dyn Fn(Lang, &str) -> bool) -> Vec<usize> {
        let own: HashSet<&str> = units.iter().filter_map(sci_resolve::published).collect();
        let spaces: HashSet<&str> = units.iter().filter(|u| !u.library).flat_map(|u| u.namespaces()).collect();
        // Most of its namespaces are declared here: this is the package itself.
        let same = |g: &Group| 2 * g.marks.iter().filter(|m| spaces.contains(m.as_str())).count() > g.marks.len();
        let marks = marks(self.groups.iter());
        let ours = units.iter().filter(|u| self.langs.contains(&u.lang) && (u.manifest || !u.library));
        let uses: HashSet<&str> = ours.flat_map(|u| &u.uses).map(|n| &**n).collect();
        let mut todo: Vec<u32> = uses.iter().flat_map(|n| asked(&marks, n)).collect();
        todo.extend((0..self.groups.len() as u32).filter(|g| self.groups[*g as usize].marks.is_empty()));
        // One .NET at a time: the newest, unless only older ones are asked for.
        if self.langs == [Lang::CSharp] {
            let new = uses.contains("net10") || !uses.contains("net8");
            todo.retain(|g| !matches!(&*self.groups[*g as usize].name, "net8" | "net10"));
            todo.extend(asked(&marks, if new { "net10" } else { "net8" }));
        }
        let mut out = HashSet::new();
        for _ in 0..=DEEP {
            for g in std::mem::take(&mut todo) {
                let group = &self.groups[g as usize];
                let ours = !group.marks.is_empty() && (own.contains(&*group.name) || same(group) || installed(self.langs[0], &group.name));
                if !ours && out.insert(g as usize) {
                    todo.extend(&group.needs);
                }
            }
        }
        let mut out: Vec<usize> = out.into_iter().collect();
        out.sort_unstable();
        out
    }

    fn block(&self, group: usize) -> &[u8] {
        let group = &self.groups[group];
        self.blocks.get(group.start as usize..group.end as usize).unwrap_or(&[])
    }

    fn files(&self, group: usize, base: &Base) -> Option<Files> {
        let text = if group == self.base as usize {
            zstd::bulk::decompress(self.block(group), LARGEST).ok()?
        } else {
            let base = base.get_or_init(|| {
                let text = zstd::bulk::decompress(self.block(self.base as usize), LARGEST).ok()?;
                Some(DecoderDictionary::copy(&text))
            });
            let mut reader = zstd::bulk::Decompressor::with_prepared_dictionary(base.as_ref()?).ok()?;
            reader.decompress(self.block(group), LARGEST).ok()?
        };
        postcard::from_bytes(&text).ok()
    }
}

/// The text of the base of a pack, once somebody needs it.
type Base = OnceLock<Option<DecoderDictionary<'static>>>;

type Marks<'a> = HashMap<&'a str, Vec<u32>>;

fn marks<'a>(groups: impl Iterator<Item = &'a Group>) -> Marks<'a> {
    let mut out = Marks::new();
    for (i, group) in groups.enumerate() {
        for mark in &group.marks {
            out.entry(mark).or_default().push(i as u32);
        }
    }
    out
}

/// The groups of the longest part of `name` that is a mark.
fn asked<'a>(marks: &'a Marks, name: &str) -> impl Iterator<Item = u32> + 'a {
    prefixes(name).find_map(|p| marks.get(p)).into_iter().flatten().copied()
}

/// What `packs` have for the project of `units`. `installed` says which
/// packages it has at hand: those are read where they are.
pub fn of(packs: &[Pack], units: &[Unit], cache: &Path, installed: &dyn Fn(Lang, &str) -> bool) -> Vec<Unit> {
    let langs: HashSet<Lang> = units.iter().filter(|u| !u.manifest).map(|u| u.lang).collect();
    let packs: Vec<(&Pack, Base)> =
        packs.iter().filter(|p| p.langs.iter().any(|l| langs.contains(l))).map(|p| (p, Base::new())).collect();
    let mut blocks: Vec<(&(&Pack, Base), usize)> = Vec::new();
    let mut kept: Vec<Kept> = Vec::new();
    for one in &packs {
        let base = blake3::hash(one.0.block(one.0.base as usize));
        for group in one.0.chosen(units, installed) {
            blocks.push((one, group));
            kept.push(Kept::of(cache, base.as_bytes(), one.0.block(group)));
        }
    }
    let mut found: Vec<Option<Vec<Unit>>> = each(blocks.len(), |i| kept[i].get());
    let new: Vec<usize> = (0..blocks.len()).filter(|i| found[*i].is_none()).collect();
    // A few at a time: the texts and what their reading leaves behind weigh more
    // than what is kept of them.
    for new in new.chunks(32) {
        let files: Vec<Files> = each(new.len(), |i| {
            let ((pack, base), group) = blocks[new[i]];
            pack.files(group, base).unwrap_or_default()
        });
        let flat: Vec<(usize, usize)> = (0..new.len()).flat_map(|g| (0..files[g].len()).map(move |f| (g, f))).collect();
        let paths: Vec<HashSet<&str>> = files.iter().map(|g| g.iter().map(|f| &*f.0).collect()).collect();
        let read = each(flat.len(), |i| unit(&files[flat[i].0][flat[i].1], &paths[flat[i].0]));
        let mut units: Vec<Vec<Unit>> = files.iter().map(|_| Vec::new()).collect();
        for ((group, _), unit) in flat.iter().zip(read) {
            units[*group].extend(unit);
        }
        // What could not be unpacked is tried again next time.
        each(new.len(), |i| if !files[i].is_empty() { kept[new[i]].put(&units[i]) });
        drop(paths);
        drop(files);
        // As the next run will have it: in one piece.
        for (at, units) in new.iter().zip(units) {
            found[*at] = kept[*at].get().or(Some(units));
        }
    }
    found.into_iter().flatten().flatten().collect()
}

fn parse(files: &Files) -> Vec<Unit> {
    let paths = files.iter().map(|f| &*f.0).collect();
    files.iter().filter_map(|f| unit(f, &paths)).collect()
}

fn unit((path, text): &(String, String), paths: &HashSet<&str>) -> Option<Unit> {
    if sci_resolve::is_manifest(path.rsplit('/').next().unwrap_or("")) {
        return Some(Unit { library: true, ..sci_resolve::manifest(path, text) });
    }
    if let Some(unit) = sci_resolve::declarations(path, text) {
        return Some(unit);
    }
    let tree = sci_langs::read(path, text)?;
    let module = (sci_resolve::rules::of(tree.lang).module_of)(path, paths);
    Some(slim(sci_resolve::read(&tree, text, path, &module, true)))
}

/// Rust reads the types of a library in `Unit::rust` alone: said twice, those of
/// its 160,000 functions weigh more than a project.
fn slim(mut unit: Unit) -> Unit {
    if unit.lang == Lang::Rust {
        for f in &mut unit.functions {
            let owner = std::mem::replace(&mut f.owner, Owner::None);
            *f = FnDecl { flags: f.flags, ..FnDecl::new(f.name.clone(), f.path.clone(), f.node, f.span, owner) };
        }
        for c in &mut unit.classes {
            *c = ClassDecl::new(c.name.clone(), c.path.clone(), c.node, c.span, c.op, c.outer);
        }
        unit.bounds = Vec::new();
    }
    unit
}

fn readable(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or("");
    sci_resolve::is_manifest(name) || sci_langs::may_read(path) && !path.ends_with(".html") && !path.ends_with(".htm") || path.ends_with(".rbs")
}

fn below(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            below(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The units of a group, read before: their checksum, then themselves. Written
/// aside and put in place at once: whoever reads finds all of it or nothing.
struct Kept(PathBuf);

impl Kept {
    fn of(cache: &Path, base: &[u8], block: &[u8]) -> Self {
        let id = blake3::Hasher::new().update(base).update(block).finalize().to_hex();
        Self(cache.join(format!("library-{VERSION}")).join(&id[..32]))
    }

    fn get(&self) -> Option<Vec<Unit>> {
        let bytes = std::fs::read(&self.0).ok()?;
        let (sum, packed) = bytes.split_first_chunk::<32>()?;
        if *blake3::hash(packed).as_bytes() != *sum {
            return None;
        }
        let units: Vec<Unit> = postcard::from_bytes(&zstd::bulk::decompress(packed, 4 * LARGEST).ok()?).ok()?;
        Some(units.into_iter().map(slim).collect())
    }

    /// Without a cache the next run reads again.
    fn put(&self, units: &[Unit]) {
        static WRITERS: AtomicUsize = AtomicUsize::new(0);
        let Some(dir) = self.0.parent() else { return };
        if !dir.exists() {
            old(dir);
            let _ = std::fs::create_dir_all(dir);
        }
        let packed = zstd::bulk::compress(&postcard::to_stdvec(units).expect("plain data"), 1).expect("in memory");
        let aside = dir.join(format!("{}-{}.new", std::process::id(), WRITERS.fetch_add(1, Ordering::Relaxed)));
        let bytes = [&blake3::hash(&packed).as_bytes()[..], &packed].concat();
        if std::fs::write(&aside, bytes).and_then(|()| std::fs::rename(&aside, &self.0)).is_err() {
            let _ = std::fs::remove_file(&aside);
        }
    }
}

/// Takes away what versions before this one left next to `dir`.
fn old(dir: &Path) {
    for entry in dir.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let version = name.to_str().and_then(|n| n.strip_prefix("library-")).and_then(|v| v.parse::<u32>().ok());
        if version.is_some_and(|v| v < VERSION) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// `work(0)`, `work(1)`, … on every processor.
fn each<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    crate::parallel(&(0..count).collect::<Vec<_>>(), |i| work(*i))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STUBS: [(&str, &str); 6] = [
        ("python/stdlib/os.pyi", "def getcwd() -> str: ..."),
        ("python/packages/requests/__init__.pyi", "from urllib3 import Pool\ndef get(url: str) -> Pool: ..."),
        ("python/packages/urllib3.pyi", "class Pool:\n    def close(self) -> None: ..."),
        ("python/packages/other.pyi", "def one(): ..."),
        ("ruby/gems/rspec-core/a.rbs", "module RSpec\nend"),
        ("ruby/gems/DEPS", "rspec: rspec-core"),
    ];

    fn stubs() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in STUBS {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn paths(packs: &[Pack], units: &[Unit], cache: &Path, has: &str) -> Vec<String> {
        of(packs, units, cache, &|_, name| name == has).iter().map(|u| u.path.to_string()).collect()
    }

    fn project(path: &str, text: &str) -> Vec<Unit> {
        vec![unit(&(path.into(), text.into()), &HashSet::new()).map(|u| Unit { library: false, ..u }).unwrap()]
    }

    #[test]
    fn only_what_a_project_names() {
        let (dir, cache) = (stubs(), tempfile::tempdir().unwrap());
        let packs = ["python", "ruby"].map(|name| Pack::build(dir.path(), name).unwrap());
        let using = project("a.py", "import requests.api");
        let all = ["stdlib/os.pyi", "requests/__init__.pyi", "urllib3.pyi"];
        let mut found = paths(&packs, &using, cache.path(), "");
        found.sort_by_key(|p| all.iter().position(|a| a.ends_with(p.as_str())));
        assert!(found.len() == 3 && !found.iter().any(|p| p.contains("other")), "{found:?}");
        assert_eq!(paths(&packs, &using, cache.path(), "requests").len(), 1, "read where it is installed");
        let itself = [using, project("src/requests/__init__.py", "def get(): ...")].map(|mut u| u.remove(0));
        assert_eq!(paths(&packs, &itself, cache.path(), "").len(), 1, "nobody is their own library");
        assert_eq!(paths(&packs, &project("a.py", "1"), cache.path(), "").len(), 1);
        assert_eq!(paths(&packs, &project("a.rb", "require 'rspec'"), cache.path(), ""), ["gems/rspec-core/a.rbs"]);
    }

    #[test]
    fn damage_never_blocks() {
        let (dir, cache) = (stubs(), tempfile::tempdir().unwrap());
        let bytes = Pack::build(dir.path(), "python").unwrap().bytes();
        let using = project("a.py", "import requests");
        for at in 0..bytes.len() {
            let mut one = bytes.clone();
            one[at] ^= 0x55;
            for one in [one, bytes[..at].to_vec()] {
                let pack: Vec<Pack> = Pack::open(one.leak()).into_iter().collect();
                paths(&pack, &using, cache.path(), "");
            }
        }
        let cache = tempfile::tempdir().unwrap();
        let pack = [Pack::open(bytes.leak()).unwrap()];
        let whole = paths(&pack, &using, cache.path(), "");
        assert_eq!(whole.len(), 3);
        for file in std::fs::read_dir(cache.path().join(format!("library-{VERSION}"))).unwrap() {
            let path = file.unwrap().path();
            let mut kept = std::fs::read(&path).unwrap();
            let last = kept.len() - 1;
            kept[last] ^= 1;
            std::fs::write(path, kept).unwrap();
        }
        assert_eq!(paths(&pack, &using, cache.path(), ""), whole);
        // Nowhere to keep them.
        assert_eq!(paths(&pack, &using, Path::new("/dev/null/x"), ""), whole);
    }

    #[test]
    fn two_at_once() {
        let (dir, cache) = (stubs(), tempfile::tempdir().unwrap());
        let pack = [Pack::build(dir.path(), "python").unwrap()];
        let using = project("a.py", "import requests");
        let runs = each(32, |_| paths(&pack, &using, cache.path(), ""));
        assert!(runs.iter().all(|r| r.len() == 3 && *r == runs[0]));
        let left = std::fs::read_dir(cache.path().join(format!("library-{VERSION}"))).unwrap();
        assert!(left.flatten().all(|f| f.path().extension().is_none()));
    }

    #[test]
    fn those_of_this_binary_are_whole() {
        let packs = shipped();
        assert_eq!(packs.len(), SHIPPED.len());
        for pack in &packs {
            let base = Base::new();
            assert!((0..pack.groups.len()).all(|g| pack.files(g, &base).is_some()));
        }
        assert!(SHIPPED.iter().all(|p| p.len() < 5_000_000) && SHIPPED.iter().map(|p| p.len()).sum::<usize>() < 18_000_000);
    }
}
