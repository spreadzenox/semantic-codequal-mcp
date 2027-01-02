//! Files that hold the same functions on purpose: one for each system, one built from the other or
//! written beside it in another ending, one copied whole. What one of them repeats of the other was
//! not written by mistake.
use crate::record::Function;
use crate::Functions;
use sci_find::terms::Terms;
use sci_uast::Lang;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Names of systems and of processors, in the name of a file or a folder.
pub const SYSTEMS: [&str; 35] = [
    "windows", "win", "win32", "win64", "posix", "unix", "linux", "darwin", "macos", "mac", "osx", "bsd", "freebsd", "openbsd", "netbsd", "solaris", "illumos",
    "plan9", "android", "ios", "wasm", "arm", "arm64", "aarch64", "x86", "x64", "amd64", "riscv64", "loong64", "mips64", "ppc64", "ppc64le", "s390x", "neon", "sse",
];
/// Files of one name compared with each other, at most: beyond, only those whose folders have one name too.
const CROWD: usize = 64;
/// Other files that two folders share, at least, for one to be the mirror of the other.
const MIRROR: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Twin {
    /// The same path but for the name of a system: `thread.c` and `thread_win32.c`.
    System,
    /// The same name in another ending of the language: `queue.ts` and `Queue.mjs`.
    Ending,
    /// The same name in another folder.
    Copy,
}

/// What stands before the longest end that two paths share, from the name of the file on: `plugin/` and nothing,
/// of `plugin/src/a.py` and `src/a.py`.
fn roots<'a>(a: &'a str, b: &'a str) -> Option<(&'a str, &'a str)> {
    let same = a.rsplit('/').zip(b.rsplit('/')).take_while(|(x, y)| x == y).map(|(x, _)| x.len() + 1).sum::<usize>();
    let before = |path: &'a str| &path[..(path.len() + 1).saturating_sub(same)];
    (a != b && same > 0).then(|| (before(a), before(b)))
}

/// A path as its twins write it.
#[derive(PartialEq, Eq)]
struct Named {
    folder: Vec<String>,
    stem: String,
    systems: BTreeSet<String>,
}

fn words(text: &str, out: &mut Vec<String>) {
    for part in text.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()) {
        if SYSTEMS.contains(&&*part.to_lowercase()) {
            out.push(part.to_lowercase());
            continue;
        }
        let chars: Vec<char> = part.chars().collect();
        let mut word = String::new();
        for (i, c) in chars.iter().enumerate() {
            // `messageQueue`, `HTTPServer`, `par2`.
            let turns = i > 0 && {
                let (before, next) = (chars[i - 1], chars.get(i + 1));
                c.is_uppercase() && (!before.is_uppercase() || next.is_some_and(|n| n.is_lowercase())) || c.is_numeric() != before.is_numeric()
            };
            if turns {
                out.push(std::mem::take(&mut word));
            }
            word.extend(c.to_lowercase());
        }
        out.push(word);
    }
}

fn parts(path: &str) -> (&str, &str, &str) {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
    (folder, stem, ending)
}

impl Named {
    fn new(path: &str) -> Self {
        let (folder, stem, _) = parts(path);
        let mut systems = BTreeSet::new();
        let mut plain = |text: &str| {
            let mut all = Vec::new();
            words(text, &mut all);
            all.retain(|w| {
                let system = SYSTEMS.contains(&&**w);
                if system {
                    systems.insert(w.clone());
                }
                !system
            });
            all.join(" ")
        };
        let folder = folder.split('/').map(&mut plain).collect();
        let stem = plain(stem);
        Self { folder, stem, systems }
    }
}

/// What the names of two files say they are to each other.
pub fn named(a: &str, b: &str) -> Option<Twin> {
    let (x, y) = (Named::new(a), Named::new(b));
    if a == b || x.stem != y.stem || x.stem.is_empty() && (x.systems.is_empty() || y.systems.is_empty()) {
        return None;
    }
    if x.folder == y.folder && x.systems != y.systems {
        return Some(Twin::System);
    }
    let ((_, _, e), (_, _, f)) = (parts(a), parts(b));
    Some(if e == f { Twin::Copy } else { Twin::Ending })
}

/// Whether a build takes this file or another by the end of its name: `clock_linux.go`, `Button.ios.tsx`.
fn picked(path: &str) -> bool {
    let (_, stem, ending) = parts(path);
    match ending {
        "go" => stem.strip_suffix("_test").unwrap_or(stem).rsplit_once('_').is_some_and(|(_, s)| SYSTEMS.contains(&s) && !matches!(s, "win" | "win32" | "win64" | "posix" | "unix" | "macos" | "mac" | "osx" | "bsd" | "aarch64" | "x86" | "x64" | "neon" | "sse")),
        "ts" | "tsx" | "js" | "jsx" => stem.ends_with(".ios") || stem.ends_with(".android"),
        _ => false,
    }
}

/// A file and its functions, with what each says.
pub(crate) struct Side<'a> {
    pub path: &'a str,
    pub lang: Lang,
    pub functions: Vec<(&'a Function, &'a Terms)>,
}

/// Whether two files are twins: their names say so, and their functions agree.
pub(crate) fn between(a: &Side, b: &Side) -> Option<Twin> {
    if a.lang.family() != b.lang.family() {
        return None;
    }
    let twin = named(a.path, b.path)?;
    fn by_name<'a>(side: &Side<'a>) -> HashMap<(&'a str, &'a str), &'a Terms> {
        side.functions.iter().map(|(f, terms)| ((&*f.holder, &*f.name), *terms)).collect()
    }
    let (x, y) = (by_name(a), by_name(b));
    let both = x.iter().filter_map(|(name, terms)| Some((*terms, *y.get(name)?)));
    let (count, same) = both.fold((0, 0), |(n, same), (p, q)| (n + 1, same + usize::from(p == q)));
    let least = x.len().min(y.len());
    let agree = match twin {
        Twin::System => count >= 2 || count == 1 && picked(a.path) && picked(b.path),
        Twin::Ending => count > 0 && 2 * count >= least,
        // One function in common says that the files are copies only when it is all they have.
        Twin::Copy => (count > 1 || count == 1 && x.len() == y.len()) && 5 * count >= 4 * least && 2 * same >= count,
    };
    agree.then_some(twin)
}

/// Files by the twins they have.
#[derive(Default)]
pub struct Groups {
    /// One file for the project, written for each system or in two endings: the first of them.
    one: HashMap<String, String>,
    /// Copied whole: the first of them.
    copied: HashMap<String, String>,
}

impl Groups {
    /// Places that could be merged, of these: two twins are one.
    pub fn count<'a>(&self, places: impl Iterator<Item = &'a str>) -> usize {
        let mut files: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
        for path in places {
            *files.entry(self.one.get(path).map_or(path, |p| p)).or_default().entry(path).or_default() += 1;
        }
        files.values().filter_map(|twins| twins.values().max()).sum()
    }

    /// The files copied whole that hold these places, one each: the name of their group.
    pub fn copy<'a>(&self, mut places: impl Iterator<Item = &'a str>) -> Option<&str> {
        let mut seen = BTreeSet::new();
        let first = places.next()?;
        seen.insert(first);
        let group = self.copied.get(first)?;
        places.all(|p| seen.insert(p) && self.copied.get(p) == Some(group)).then_some(group)
    }
}

impl Functions {
    pub fn groups(&self) -> Groups {
        let mut out = Groups::default();
        for (a, b, twin) in self.twins() {
            let of = if twin == Twin::Copy { &mut out.copied } else { &mut out.one };
            let [a, b] = [a, b].map(|f| self.files[f].0.clone());
            let [x, y] = [&a, &b].map(|p| of.get(p).unwrap_or(p).clone());
            of.insert(a, x.clone());
            of.insert(b, x.clone());
            of.values_mut().filter(|first| **first == y).for_each(|first| *first = x.clone());
        }
        out
    }

    pub(crate) fn side(&self, file: usize) -> Side<'_> {
        let (path, outline) = &self.files[file];
        Side { path, lang: outline.lang, functions: outline.functions.iter().zip(self.terms_in(file)).collect() }
    }

    /// Whether two paths are one place of two folders kept the same: most of the other files that both hold have the same functions.
    pub fn mirrored(&self, a: &str, b: &str) -> bool {
        let Some((x, y)) = roots(a, b) else { return false };
        let (long, short) = if x.len() < y.len() { (y, x) } else { (x, y) };
        let at: HashMap<&str, usize> = self.files.iter().enumerate().map(|(i, (path, _))| (&**path, i)).collect();
        let others = at.iter().filter(|(path, i)| **path != a && **path != b && !self.files[**i].1.functions.is_empty());
        let names = |i: usize| self.files[i].1.functions.iter().map(|f| (&f.holder, &f.name));
        let alike = |i: usize, j: usize| names(i).eq(names(j)) && self.terms_in(i) == self.terms_in(j);
        let pairs = others.filter_map(|(path, i)| Some((*i, *at.get(&*format!("{short}{}", path.strip_prefix(long)?))?)));
        let (count, same) = pairs.fold((0, 0), |(n, same), (i, j)| (n + 1, same + usize::from(alike(i, j))));
        count >= MIRROR && 2 * same > count
    }

    /// Every two files that are twins, as places in `files`, in order.
    pub fn twins(&self) -> Vec<(usize, usize, Twin)> {
        self.twins_of(|_| true)
    }

    /// The same, of the files asked about.
    pub fn twins_of(&self, asked: impl Fn(usize) -> bool) -> Vec<(usize, usize, Twin)> {
        let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for (i, (path, outline)) in self.files.iter().enumerate() {
            if !outline.functions.is_empty() {
                groups.entry((Named::new(path).stem, String::new())).or_default().push(i);
            }
        }
        let (large, mut groups): (Vec<_>, Vec<_>) = groups.into_iter().partition(|(_, files)| files.len() > CROWD);
        let mut near: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for ((stem, _), files) in large {
            for i in files {
                let folder = Named::new(&self.files[i].0).folder.pop().unwrap_or_default();
                near.entry((stem.clone(), folder)).or_default().push(i);
            }
        }
        groups.extend(near.into_iter().filter(|(_, files)| files.len() <= CROWD));
        groups.retain(|(_, files)| files.iter().any(|i| asked(*i)));
        let found = crate::parallel(&groups, |(_, files)| {
            let sides: Vec<Side> = files.iter().map(|i| self.side(*i)).collect();
            let pair = |i: usize, j: usize| Some((files[i], files[j], between(&sides[i], &sides[j])?));
            (0..files.len()).flat_map(|j| (0..j).map(move |i| (i, j))).filter_map(|(i, j)| pair(i, j)).collect::<Vec<_>>()
        });
        let mut out: Vec<_> = found.into_iter().flatten().filter(|(i, j, _)| asked(*i) || asked(*j)).collect();
        out.sort_unstable();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{named, picked, roots, Groups, Twin};

    #[test]
    fn what_stands_before_the_same_end() {
        assert_eq!(roots("plugin/src/a.py", "src/a.py"), Some(("plugin/", "")));
        assert_eq!(roots("one/src/a.py", "two/src/a.py"), Some(("one/", "two/")));
        assert_eq!(roots("a.py", "lib/a.py"), Some(("", "lib/")));
        assert_eq!(roots("src/a.py", "src/b.py"), None);
        assert_eq!(roots("src/a.py", "src/a.py"), None);
    }

    #[test]
    fn names_say_what_two_files_are() {
        for (a, b, twin) in [
            ("src/os_thread.c", "src/os_thread_win32.c", Some(Twin::System)),
            ("native/launcher-macos.cc", "native/launcher-win.cc", Some(Twin::System)),
            ("src/linux/clock.rs", "src/macos/clock.rs", Some(Twin::System)),
            ("src/linux.rs", "src/macos.rs", Some(Twin::System)),
            ("message-queue.ts", "MessageQueue.mjs", Some(Twin::Ending)),
            ("scripts/guard.py", "plugin/scripts/guard.py", Some(Twin::Copy)),
            ("app/prices_win32.py", "plugin/prices.py", Some(Twin::Copy)),
            ("python/updater.go", "java/python_updater.go", None),
            ("a/one.go", "a/two.go", None),
            ("a/one.go", "a/one.go", None),
        ] {
            assert_eq!(named(a, b), twin, "{a} {b}");
            assert_eq!(named(b, a), twin, "{b} {a}");
        }
    }

    #[test]
    fn a_build_takes_one_by_its_name() {
        assert!(["a/clock_linux.go", "clock_openbsd_arm64.go", "clock_windows_test.go", "app/Button.ios.tsx", "Button.android.js"].iter().all(|p| picked(p)));
        assert!(!["a/linux.go", "clock_unix.go", "clock.go", "ios/Button.tsx", "clock_linux.c", "Button.web.ts"].iter().any(|p| picked(p)));
    }

    #[test]
    fn twins_are_one_place() {
        let of = |pairs: &[(&str, &str)]| pairs.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();
        let groups = Groups { one: of(&[("a.c", "a.c"), ("a_win.c", "a.c")]), copied: of(&[("x/b.py", "x/b.py"), ("y/b.py", "x/b.py")]) };
        let count = |paths: &[&str]| groups.count(paths.iter().copied());
        assert_eq!([count(&["a.c", "a_win.c"]), count(&["a.c", "a_win.c", "c.c"]), count(&["a.c", "a.c", "a_win.c"]), count(&["x/b.py", "y/b.py"])], [1, 2, 2, 2]);
        let copy = |paths: &[&str]| groups.copy(paths.iter().copied()).is_some();
        assert_eq!([copy(&["x/b.py", "y/b.py"]), copy(&["x/b.py", "x/b.py"]), copy(&["x/b.py", "c.py"])], [true, false, false]);
    }
}
