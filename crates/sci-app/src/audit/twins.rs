//! Files that are twins, as [`sci_engine::twins`] says, and what it does not
//! say: a folder whose files are all copies of those of another one is told
//! once. What two files repeat of each other on purpose, one for each system or
//! one built from the other, is not told at all.
use super::{Ground, Item, Kind, Place};
use sci_engine::files::below;
use sci_engine::twins::Twin;
use std::collections::{BTreeMap, HashMap};

/// Copied files under two folders that make the folders copies, when they are half of one.
const FILES: usize = 3;
/// How often two copies are worth making one. All equal to the byte, something
/// keeps them so: a build, a copy for a second product. Folders without one
/// equal file are kept apart on purpose: one for each database, or each system.
/// Files of a few short functions can be twins by their functions and share few
/// lines: they are not worth making one. Not measured yet.
const KEPT: f32 = 0.3;
const APART: f32 = 0.4;

/// Why neither is stated: of three told to two readers, one was worth it to one of them.
pub(super) const TWIN: &str = "twin files";

/// Part of the lines of both files that stand in the other, to be worth making one.
const SHARE: f32 = 0.6;
/// Shorter files, in lines, are what each such file has to write.
pub(super) const SHORT: u32 = 20;

type Pair<'a> = (&'a str, &'a str);

/// The twins of a project: what to tell of them, and which file stands for which.
#[derive(Default)]
pub struct Twins {
    files: HashMap<String, String>,
    /// The folder that stands for the copy, by the copy, the deepest first.
    folders: Vec<(String, String)>,
}

impl Twins {
    #[cfg(test)]
    pub fn copied(copy: &str, first: &str) -> Self {
        Self { files: HashMap::new(), folders: vec![(copy.into(), first.into())] }
    }

    /// What the parts repeat of the whole is said of the whole.
    pub fn join(&mut self, whole: &str, parts: &[String]) {
        let one = self.one(whole);
        for part in parts.iter().filter(|p| **p != one) {
            self.files.entry(part.clone()).or_insert_with(|| one.clone());
        }
    }

    /// The path that a file and its twins have in common.
    pub fn one<'a>(&'a self, path: &'a str) -> String {
        if let Some(first) = self.files.get(path) {
            return first.clone();
        }
        // Without functions, a file is known by the folder it was copied with.
        let copied = self.folders.iter().find(|(copy, _)| below(path, copy));
        copied.map_or_else(|| path.to_owned(), |(copy, first)| if first.is_empty() { path[copy.len() + 1..].to_owned() } else { format!("{first}{}", &path[copy.len()..]) })
    }
}

pub(super) fn lines(p: &Place) -> u32 {
    p.lines.1 - p.lines.0 + 1
}

/// The lines of a text that say something: not a brace, not a blank.
pub(super) fn telling(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() > 3).collect()
}

/// Whether most lines of both texts stand in the other.
fn alike(a: &str, b: &str) -> bool {
    fn lines(text: &str) -> HashMap<&str, u32> {
        let mut out = HashMap::new();
        telling(text).into_iter().for_each(|l| *out.entry(l).or_default() += 1);
        out
    }
    let (a, b) = (lines(a), lines(b));
    let common: u32 = a.iter().map(|(l, n)| *n.min(b.get(l).unwrap_or(&0))).sum();
    common as f32 >= SHARE * a.values().sum::<u32>().max(b.values().sum()) as f32
}

/// The folders above the part of two paths that is the same: `x/src/a.py` and
/// `y/src/a.py` give `x` and `y`. `None` when the files have different names.
fn above<'a>(a: &'a str, b: &'a str) -> Option<Pair<'a>> {
    let (mut x, mut y) = (a, b);
    loop {
        let (p, q) = (x.rsplit_once('/').unwrap_or(("", x)), y.rsplit_once('/').unwrap_or(("", y)));
        if p.1 != q.1 || x.is_empty() || y.is_empty() {
            return (x.len() < a.len()).then_some((x, y));
        }
        (x, y) = (p.0, q.0);
    }
}

/// Pairs that have an end in common are one set.
fn sets<'a, T>(pairs: Vec<(Pair<'a>, T)>) -> Vec<(Vec<&'a str>, Vec<T>)> {
    let mut out: Vec<(Vec<&str>, Vec<T>)> = Vec::new();
    for ((a, b), what) in pairs {
        let (joined, apart): (Vec<_>, Vec<_>) = out.into_iter().partition(|(s, _)| s.contains(&a) || s.contains(&b));
        out = apart;
        let mut one = (vec![a, b], vec![what]);
        for (names, whats) in joined {
            one.0.extend(names);
            one.1.extend(whats);
        }
        // The one nearest the root is most often the source.
        one.0.sort_unstable_by_key(|n| (n.len(), *n));
        one.0.dedup();
        out.push(one);
    }
    out
}

pub fn twins(g: &Ground) -> (Twins, Vec<Item>) {
    let files = &g.ready.functions.files;
    let lines: HashMap<&str, u32> = files.iter().map(|(p, o)| (p.as_str(), o.lines)).collect();
    let all: Vec<(Pair, Twin)> = g.ready.functions.twins().into_iter().map(|(a, b, twin)| ((files[a].0.as_str(), files[b].0.as_str()), twin)).collect();
    let mut known = Twins::default();
    for (names, _) in sets(all.iter().map(|(p, t)| (*p, *t)).collect()) {
        known.files.extend(names[1..].iter().map(|n| ((*n).to_owned(), names[0].to_owned())));
    }

    let copies: Vec<Pair> = all.iter().filter(|(_, t)| *t == Twin::Copy).map(|(p, _)| *p).filter(|(a, b)| !sci_dup::is_test(a) && !sci_dup::is_test(b)).collect();
    let mut folders: BTreeMap<Pair, Vec<Pair>> = BTreeMap::new();
    for (a, b) in &copies {
        match above(a, b) {
            Some((x, y)) if x <= y => folders.entry((x, y)).or_default().push((*a, *b)),
            Some((x, y)) => folders.entry((y, x)).or_default().push((*b, *a)),
            None => {}
        }
    }
    folders.retain(|(a, b), held| {
        let count = |folder: &str| lines.keys().filter(|p| below(p, folder)).count();
        held.len() >= FILES && 2 * held.len() >= count(a).min(count(b))
    });
    let told = |a: &str, b: &str| folders.values().flatten().any(|p| *p == (a, b) || *p == (b, a));
    let root = g.app.engine().root();
    let mut open: HashMap<&str, String> = copies.iter().flat_map(|(a, b)| [*a, *b]).map(|p| (p, String::new())).collect();
    open.iter_mut().for_each(|(p, text)| *text = String::from_utf8_lossy(&std::fs::read(root.join(p)).unwrap_or_default()).into_owned());
    let near = |(a, b): &Pair| lines[a].min(lines[b]) >= SHORT && alike(&open[a], &open[b]);
    let alone = copies.iter().filter(|(a, b)| !told(a, b)).map(|p| (*p, vec![*p]));
    let (close, far): (Vec<_>, Vec<_>) = alone.partition(|(p, _)| near(p));
    let folders = sets(folders.into_iter().collect());
    known.folders = folders.iter().flat_map(|(names, _)| names[1..].iter().map(|n| ((*n).to_owned(), names[0].to_owned()))).collect();
    known.folders.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));

    let mut out = Vec::new();
    for (list, folder) in [(folders, true), (sets(close), false), (sets(far), false)] {
        for (names, held) in list {
            let held: Vec<Pair> = held.into_iter().flatten().collect();
            // Copied into two other folders too: said of the folders.
            if !folder && names.iter().all(|n| known.one(n) == known.one(names[0]) && known.folders.iter().any(|(c, f)| below(n, c) || below(n, f))) {
                continue;
            }
            let (count, equal) = (held.len(), held.iter().filter(|(a, b)| open[a] == open[b]).count());
            let apart = equal < count && !(folder && equal == 0) && 2 * held.iter().filter(|p| near(p)).count() > count;
            let mut each: Vec<&str> = held.iter().flat_map(|p| [p.0, p.1]).collect();
            each.sort_unstable();
            each.dedup();
            let what = if folder { "folders" } else { "files" };
            let why = match equal {
                n if n == count => format!("{} {what} are the same, to the byte", names.len()),
                _ if !folder => format!("{} {what} are copies, already apart in some lines", names.len()),
                n => format!("{} {what} are copies: of {count} pair{} of files, {n} are equal and {} already apart", names.len(), if count == 1 { "" } else { "s" }, count - n),
            };
            let every: u32 = each.iter().filter_map(|p| lines.get(p)).sum();
            out.push(Item {
                kind: Kind::Twin,
                places: names.iter().map(|n| Place { path: if n.is_empty() { ".".into() } else { (*n).to_owned() }, lines: (0, 0), name: String::new() }).collect(),
                chance: if apart { APART } else { KEPT },
                lines: every - every / names.len() as u32,
                why,
                gain: None,
                next: "keep one, or have the others made from it".into(),
                also: Vec::new(),
                ids: Vec::new(),
                held: TWIN,
                unread: false,
            });
        }
    }
    out.retain(|i| i.places.iter().any(|p| p.path == "." || g.inside(&p.path)));
    (known, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_what_stands_above_the_same_end() {
        assert_eq!(above("x/src/a.py", "y/src/a.py"), Some(("x", "y")));
        assert_eq!(above("src/a.py", "dist/src/a.py"), Some(("", "dist")));
        assert_eq!(above("src/a.py", "src/b.py"), None);
    }

    #[test]
    fn a_name_in_common_is_not_a_copy() {
        let one = "def show(page):\n    title = page.title\n    print(title)\n    return page.close()\n";
        assert!(alike(one, &one.replace("print(title)", "log(title)")));
        assert!(!alike(one, "def show(page):\n    rows = page.rows()\n    return len(rows)\n"));
    }

    #[test]
    fn three_copies_are_one_set() {
        let out = sets(vec![(("a", "b"), 1), (("c", "d"), 2), (("b", "c"), 3), (("x", "y"), 4)]);
        assert_eq!(out.iter().map(|s| s.0.clone()).collect::<Vec<_>>(), [vec!["a", "b", "c", "d"], vec!["x", "y"]]);
    }

    #[test]
    fn a_file_and_its_twins_have_one_path() {
        let known = Twins { files: [("lib/a_win.c".to_owned(), "lib/a.c".to_owned())].into(), folders: vec![("plugin".into(), String::new()), ("y".into(), "x".into())] };
        assert_eq!(["lib/a_win.c", "plugin/lib/data.json", "y/b.json", "z.py"].map(|p| known.one(p)), ["lib/a.c", "lib/data.json", "x/b.json", "z.py"]);
    }
}
