//! The files side by side, and what every finder needs to know of them.
use crate::facts::{Facts, Lines};
use crate::{data, plain, say, weight};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;
use std::sync::OnceLock;

pub struct File {
    pub path: String,
    pub facts: Facts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum What {
    Table,
    Constant,
    Pattern,
    Query,
    Address,
    Resource,
    Rule,
    /// Two copies of one file, of which several things would be told.
    File,
    /// A text held several times that is no address.
    Text,
}

impl What {
    pub fn word(self) -> &'static str {
        match self {
            What::Table => "table",
            What::Constant => "constant",
            What::Pattern => "pattern",
            What::Query => "query",
            What::Address => "address",
            What::Resource => "resource",
            What::Rule => "rule",
            What::File => "file",
            What::Text => "text",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub path: String,
    pub name: String,
    pub lines: Lines,
}

/// One thing said in several places.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub what: What,
    pub places: Vec<Place>,
    /// What all of them hold, the rarest first.
    pub shares: Vec<String>,
    /// How many such things.
    pub shared: usize,
    /// Where they have already parted.
    pub drift: Vec<String>,
    /// Chance that the owner would act on it.
    pub chance: f32,
    /// Where it should be said once, when the project shows it.
    pub home: Option<String>,
    /// How many tables or constants are told in this one answer.
    pub joined: usize,
    /// Matches on the variants of enums that are not the same: told by
    /// `duplicates`, never by `audit`.
    #[serde(default)]
    pub variants: bool,
    /// What [`crate::measure`] says of it: not kept with the rest.
    #[serde(skip, default = "unknown")]
    pub numbers: [f32; crate::measure::FEATURES],
}

fn unknown() -> [f32; crate::measure::FEATURES] {
    [0.0; crate::measure::FEATURES]
}

/// A place as the finders hold it: its file is a number.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub file: usize,
    pub lines: Lines,
    pub name: String,
    /// Other files can import it.
    pub shared: bool,
    /// Held inside a function: its name cannot be imported.
    pub local: bool,
}

/// What a finder answers.
pub struct Found {
    pub what: What,
    pub spots: Vec<Spot>,
    pub shares: Vec<String>,
    pub drift: Vec<String>,
    pub chance: f32,
    /// The function that already does it.
    pub done_by: Option<Spot>,
    /// They are alike, not the same: one does not take the place of the others.
    pub apart: bool,
    /// Matches on the variants of enums that are not the same.
    pub variants: bool,
    /// Answers about one topic that meet in a file are one.
    pub topic: String,
    /// Answers told in this one.
    pub joined: usize,
    /// The chance of the least sure of them.
    pub least: f32,
    /// Which way of its finder saw it, and the numbers that made it believe so.
    pub way: u8,
    pub proof: [f32; 4],
}

impl Found {
    /// What orders the answers: the chance, and how much goes wrong when one
    /// place is forgotten. An address that moves is noticed at once; a rule that
    /// parted is not.
    fn gain(&self, project: &Project) -> f32 {
        let kind = match self.what {
            What::Rule => 1.25,
            What::File => 1.0,
            What::Resource => 1.1,
            What::Table | What::Query => 1.0,
            What::Pattern => 0.95,
            What::Constant => 0.85,
            What::Address | What::Text => 0.75,
        };
        let sides: BTreeSet<_> = self.spots.iter().filter_map(|s| project.family(s.file)).collect();
        self.chance * kind * if self.drift.is_empty() { 1.0 } else { 1.1 } * if sides.len() > 1 { 1.15 } else { 1.0 }
    }
}

pub struct Project<'a> {
    pub files: &'a [File],
    /// Files whose copies nobody has to merge: tests, what tools write, other people's code.
    pub aside: Vec<bool>,
    /// Files that hold each short text.
    held: HashMap<u32, u32>,
    /// The folder of the program each file belongs to.
    programs: Vec<&'a str>,
    /// The files that count and use each short text, in order: for [`Project::users`].
    takers: OnceLock<Vec<(u32, u32)>>,
    /// Names of the programs here, folded: packages, their folders, the
    /// folder of the repository when every file stands under it.
    names: BTreeSet<String>,
    /// Folders of programs with a manifest, with their names.
    packages: BTreeMap<&'a str, Vec<String>>,
    /// What each such folder depends on, by folder.
    edges: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

/// Files that say where a program starts.
const HEADS: &[&str] = &["package.json", "pyproject.toml", "Cargo.toml", "composer.json", "go.mod", "setup.py", "Package.swift"];

/// Whether a program starts in the folder of this file.
pub fn starts(path: &str) -> bool {
    HEADS.contains(&path.rsplit('/').next().unwrap_or(""))
}

/// Languages where a file is not what is imported.
const WHOLE: &[&str] = &["go", "cs", "java", "kt", "kts", "swift", "php", "rb", "c", "h", "cc", "cpp", "hpp", "rs", "ixx", "cppm", "ccm", "cxxm", "mxx", "c++m"];

/// `fr.json`, `pt-BR.yaml`: the same words for each language is the point.
fn language(file: &str) -> bool {
    let Some((stem, "json" | "yaml" | "yml" | "toml" | "js" | "ts" | "php" | "rb" | "py")) = file.rsplit_once('.') else { return false };
    let parts: Vec<&str> = stem.split(['-', '_']).collect();
    parts.len() < 3 && parts[0].len() == 2 && parts.iter().all(|p| (2..=4).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic())) && !matches!(stem, "db" | "ui" | "io" | "ai" | "id" | "js" | "ts" | "go" | "py" | "os")
}

/// Copies here are wanted, or cannot be avoided.
pub fn aside(path: &str) -> bool {
    use sci_dup::record::trait_::{GENERATED, TEST};
    const DIRS: &[&str] = &[
        "docs", "doc", "examples", "example", "samples", "sample", "demo", "demos", "fixtures", "fixture", "migrations", "migrate", "versions", "locales", "locale", "i18n", "lang", "translations", "seeds", "seed", "snapshots", "__snapshots__", "changelog",
        "intl", "messages", "api-docs", "regress", "regression", "fuzz", "environments", "node_modules", "bench", "benchmark", "benchmarks", "perf", "visual", "smoke", "cypress", "playwright", "stories", "fakes", "stubs",
        "evidence", "eval", "evals", "archive", "archives", "archived", "prototype", "prototypes", "spike", "spikes", "poc", "scratch", "transcripts", "transcript", "captures", "captured", "recordings", "notes", "backup", "backups",
    ];
    // Files of data that tell what happened, or what was wanted.
    const RECORDS: &[&str] = &["specs", "spec", "reports", "results", "output", "outputs", "logs", "runs", "history", "records", "snapshots", "dumps", "artifacts"];
    let lower = path.to_lowercase();
    let (dirs, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    sci_dup::path_traits(path) & (TEST | GENERATED) != 0
        || dirs.split('/').any(|d| DIRS.contains(&d) || d.starts_with('.') && d != ".github")
        || dirs.split('/').any(|d| d.ends_with("migrations")) || ["tests", "test", "seed", "seeds"].contains(&file.split('.').next().unwrap_or("")) || language(file)
        || data::format(&lower).is_some() && dirs.split('/').any(|d| RECORDS.contains(&d))
        // Each module of a build asks for the same things.
        || file.ends_with(".gradle.kts")
        || file.contains(".example.") || file.contains(".sample.") || file.contains(".stories.") || file.contains(".test") || file.contains("mock") || file.contains("fixture") || file.contains("generated")
}

impl<'a> Project<'a> {
    pub fn new(files: &'a [File]) -> Self {
        let mut held = HashMap::new();
        for file in files {
            file.facts.words.iter().for_each(|w| *held.entry(*w).or_default() += 1);
        }
        let folder = |path: &'a str| path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let heads: BTreeSet<&str> = files.iter().filter(|f| starts(&f.path)).map(|f| folder(&f.path)).collect();
        let program = |f: &'a File| std::iter::successors(Some(folder(&f.path)), |d| (!d.is_empty()).then(|| folder(d))).find(|d| heads.contains(d)).unwrap_or("");
        let mut names: BTreeSet<String> = BTreeSet::new();
        for f in files {
            for name in &f.facts.project {
                names.insert(plain::folded(name));
            }
        }
        let mut packages: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for f in files.iter().filter(|f| starts(&f.path)) {
            let dir = folder(&f.path);
            if let Some(base) = dir.rsplit('/').next().filter(|b| !b.is_empty()) {
                names.insert(plain::folded(base));
            }
            packages.entry(dir).or_default().extend(f.facts.project.iter().cloned());
        }
        // The folder of the repository, when every file stands under one and
        // it is not a folder every project has.
        const GENERIC: &[&str] = &["src", "app", "lib", "crates", "test", "tests", "docs", "scripts", "web", "server", "cmd", "pkg", "internal", "api", "client", "packages", "modules"];
        if let Some(first) = files.first().map(|f| f.path.split('/').next().unwrap_or("")) {
            if !first.is_empty() && !GENERIC.contains(&first) && files.iter().all(|f| f.path.split('/').next().unwrap_or("") == first) {
                names.insert(plain::folded(first));
            }
        }
        let mut by_name: BTreeMap<String, &str> = BTreeMap::new();
        for (dir, list) in &packages {
            for name in list.iter().map(|n| n.as_str()).chain(dir.rsplit('/').next().filter(|b| !b.is_empty()).into_iter()) {
                by_name.entry(plain::folded(name)).or_insert(dir);
                by_name.entry(plain::folded(name.rsplit('/').next().unwrap_or(name))).or_insert(dir);
            }
        }
        let mut edges: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for f in files.iter().filter(|f| starts(&f.path)) {
            let dir = folder(&f.path);
            for dep in &f.facts.deps {
                for key in [plain::folded(dep), plain::folded(dep.rsplit('/').next().unwrap_or(dep))] {
                    if let Some(to) = by_name.get(&key).filter(|to| **to != dir) {
                        edges.entry(dir).or_default().insert(to);
                        break;
                    }
                }
            }
        }
        Self { files, aside: files.iter().map(|f| aside(&f.path)).collect(), held, programs: files.iter().map(program).collect(), takers: OnceLock::new(), names, packages, edges }
    }

    /// The files that count, with their numbers.
    pub fn own(&self) -> impl Iterator<Item = (usize, &'a File)> + '_ {
        self.files.iter().enumerate().filter(|(i, _)| !self.aside[*i])
    }

    /// Whether a file only holds data.
    pub fn data(&self, file: usize) -> bool {
        data::format(&self.files[file].path).is_some()
    }

    /// How much a constant says, less when many files that are not among the
    /// `group` say it too. Found with several others it says more: `together`
    /// common words are seldom all in one place by chance.
    pub fn weight(&self, text: &str, group: usize, together: usize) -> f32 {
        let others = self.held.get(&plain::number_of(text)).map_or(0, |n| (*n as usize).saturating_sub(group));
        weight::text(text) * rare(others, 8.0, together)
    }

    /// The folder of the program a file belongs to.
    pub fn program(&self, file: usize) -> &'a str {
        self.programs[file]
    }

    /// Whether this text is the name of a program here, of its folder or of
    /// the repository: it says who wrote it, not a rule of the project.
    pub fn is_project_name(&self, text: &str) -> bool {
        self.names.contains(&plain::folded(text))
    }

    /// Whether both files belong to programs with a manifest, so what
    /// [`Project::can_import`] answers means something.
    pub fn known(&self, a: usize, b: usize) -> bool {
        self.packages.contains_key(self.programs[a]) && self.packages.contains_key(self.programs[b])
    }

    /// Whether the program of `from` can import the program of `to`: it is
    /// the same program, or it depends on it. Without a manifest on either
    /// side, nothing here says otherwise.
    pub fn can_import(&self, from: usize, to: usize) -> bool {
        let (a, b) = (self.programs[from], self.programs[to]);
        if a == b || !self.packages.contains_key(a) || !self.packages.contains_key(b) {
            return true;
        }
        let mut seen = BTreeSet::from([a]);
        let mut todo = vec![a];
        while let Some(dir) = todo.pop() {
            for next in self.edges.get(dir).into_iter().flatten() {
                if *next == b {
                    return true;
                }
                if seen.insert(next) {
                    todo.push(next);
                }
            }
        }
        false
    }

    /// The language of a file, `None` for data.
    pub fn family(&self, file: usize) -> Option<sci_uast::Lang> {
        sci_langs::lang_of(&self.files[file].path, "").or(self.files[file].facts.lang).map(sci_uast::Lang::family)
    }

    /// How many files hold a text.
    pub fn holders(&self, text: &str) -> usize {
        self.held.get(&plain::number_of(text)).map_or(0, |n| *n as usize)
    }

    /// Share of the texts of two files that both have.
    pub fn alike(&self, a: usize, b: usize) -> f32 {
        let (a, b) = (&self.files[a].facts.words, &self.files[b].facts.words);
        let both = a.iter().filter(|w| b.binary_search(w).is_ok()).count();
        both as f32 / (a.len() + b.len() - both).max(1) as f32
    }

    /// Whether a file is part of the program, not of what builds or checks it.
    pub fn speaks(&self, file: usize) -> bool {
        const TOOLS: &[&str] = &["scripts", "script", ".github", "tools", "tooling", "ci", "hack", "bin", "build"];
        !self.files[file].path.split('/').rev().skip(1).any(|d| TOOLS.contains(&d))
    }

    /// Whether a file names another.
    pub fn mentions(&self, file: usize, other: usize) -> bool {
        let name = self.files[other].path.rsplit('/').next().unwrap_or("");
        let facts = &self.files[file].facts;
        facts.files.iter().any(|w| w.ends_with(name)) || facts.imports.iter().any(|i| name.split('.').next() == Some(i))
    }

    /// Files, among those that count, that take `name` from this one.
    pub fn users(&self, file: usize, name: &str) -> usize {
        let wanted = plain::number_of(name);
        let (path, stem) = (&self.files[file].path, self.stem(file));
        let whole = path.rsplit('.').next().is_some_and(|e| WHOLE.contains(&e));
        let takers = self.takers.get_or_init(|| {
            let mut all: Vec<(u32, u32)> = self.own().flat_map(|(n, f)| f.facts.uses.iter().map(move |used| (*used, n as u32))).collect();
            all.sort_unstable();
            all.dedup();
            all
        });
        let these = takers[takers.partition_point(|t| t.0 < wanted)..].iter().take_while(|t| t.0 == wanted).map(|t| t.1 as usize);
        these.filter(|n| *n != file && (whole || self.files[*n].facts.imports.iter().any(|i| i == stem))).count()
    }

    /// The name others import a file by.
    fn stem(&self, file: usize) -> &'a str {
        let mut parts = self.files[file].path.rsplit('/');
        let stem = parts.next().and_then(|f| f.split('.').next()).unwrap_or("");
        if matches!(stem, "index" | "mod" | "__init__" | "lib") { parts.next().unwrap_or(stem) } else { stem }
    }
}

/// What is left of a weight when `others` hold it too.
pub fn rare(others: usize, usual: f32, together: usize) -> f32 {
    (1.0 + others as f32 / usual).powf(-(2.0 / together.max(2) as f32))
}

/// From evidence, which adds up, to a chance.
pub fn chance(evidence: f32, half: f32) -> f32 {
    0.9 * (1.0 - (-evidence / half * std::f32::consts::LN_2).exp())
}

/// Number of files among some places.
pub fn apart(spots: &[Spot]) -> usize {
    spots.iter().map(|s| s.file).collect::<BTreeSet<_>>().len()
}

/// Groups of items that are alike: each joins the first group whose head it is
/// like. `items` come with the best first.
pub fn gather<T>(items: Vec<T>, like: impl Fn(&T, &T) -> bool) -> Vec<Vec<T>> {
    let mut groups: Vec<Vec<T>> = Vec::new();
    for item in items {
        match groups.iter_mut().find(|g| like(&g[0], &item)) {
            Some(group) => group.push(item),
            None => groups.push(vec![item]),
        }
    }
    groups
}

/// The same where those that are alike have a key in common, without a look at the others.
fn gather_by<T, K: Hash + Eq>(items: Vec<T>, keys: impl Fn(&T) -> Vec<K>, like: impl Fn(&T, &T) -> bool) -> Vec<Vec<T>> {
    let mut groups: Vec<Vec<T>> = Vec::new();
    let mut heads: HashMap<K, Vec<usize>> = HashMap::new();
    for item in items {
        let keys = keys(&item);
        let near: BTreeSet<usize> = keys.iter().filter_map(|k| heads.get(k)).flatten().copied().collect();
        match near.into_iter().find(|g| like(&groups[*g][0], &item)) {
            Some(g) => groups[g].push(item),
            None => {
                keys.into_iter().for_each(|k| heads.entry(k).or_default().push(groups.len()));
                groups.push(vec![item]);
            }
        }
    }
    groups
}

/// The database a place is written for, from its path or its name.
fn dialect(path: &str, name: &str) -> Option<&'static str> {
    const ALL: &[&str] = &["mysql", "mariadb", "postgres", "postgresql", "sqlite", "clickhouse", "mssql", "sqlserver", "oracle", "duckdb", "relational"];
    let said = |text: &str| text.split('/').flat_map(plain::words).find_map(|w| ALL.iter().find(|d| **d == w || w.strip_suffix('3') == Some(**d)).copied());
    said(name).or_else(|| said(path))
}

/// Whether each place says it for another database: that is written once for
/// each on purpose.
fn versions(project: &Project, spots: &[Spot]) -> bool {
    let each: Vec<Option<&str>> = spots.iter().map(|s| dialect(&project.files[s.file].path, &s.name)).collect();
    each.iter().all(Option::is_some) && each.iter().collect::<BTreeSet<_>>().len() == each.len()
}

/// Several answers told as one, the surest first.
fn merge(list: Vec<Found>) -> Found {
    merge_from(0.25, list)
}

fn merge_from(least: f32, mut list: Vec<Found>) -> Found {
    list.sort_by(|a, b| b.chance.total_cmp(&a.chance).then_with(|| a.spots.cmp(&b.spots)));
    let mut list = list.into_iter();
    let mut first = list.next().expect("a group has one");
    // What is only just alike is told beside what is sure, or not at all.
    for other in list.filter(|o| o.chance > least) {
        // Each that is likely adds what is missing to be sure.
        if other.chance > 0.4 {
            first.chance += (0.97 - first.chance) * other.chance * 0.5;
        }
        first.shares.extend(other.shares);
        first.drift.extend(other.drift);
        first.spots.extend(other.spots);
        first.apart |= other.apart;
        first.variants |= other.variants;
        first.joined += other.joined;
        first.least = first.least.min(other.least).min(other.chance);
    }
    first.spots.sort();
    first.spots.dedup();
    // A table inside another of the same answer says nothing more.
    let all = first.spots.clone();
    let beside = |file: usize| all[all.partition_point(|o| o.file < file)..].iter().take_while(move |o| o.file == file);
    first.spots.retain(|s| !beside(s.file).any(|o| o.lines != s.lines && o.lines.0 <= s.lines.0 && s.lines.1 <= o.lines.1));
    if apart(&first.spots) < apart(&all) {
        first.spots = all;
    }
    let mut seen = BTreeSet::new();
    first.shares.retain(|s| seen.insert(s.clone()));
    first.drift.retain(|s| seen.insert(s.clone()));
    first
}

/// Those that `key` puts together, merged; the others as they are.
fn join<K: Ord>(found: Vec<Found>, least: f32, key: impl Fn(&Found) -> Option<K>) -> Vec<Found> {
    let mut groups = BTreeMap::<K, Vec<Found>>::new();
    let mut out = Vec::new();
    for f in found {
        match key(&f) {
            Some(k) => groups.entry(k).or_default().push(f),
            None => out.push(f),
        }
    }
    out.extend(groups.into_values().map(|g| merge_from(least, g)));
    out
}

/// Files of an answer.
fn files(f: &Found) -> BTreeSet<usize> {
    f.spots.iter().map(|s| s.file).collect()
}

/// A file that types again what many others hold is one thing to do: the list
/// of all the stored keys, say.
fn hubs(found: &[Found]) -> BTreeMap<usize, usize> {
    let mut count = BTreeMap::<usize, usize>::new();
    for f in found.iter().filter(|f| f.what == What::Constant) {
        for file in files(f) {
            if f.spots.iter().filter(|s| s.file == file).all(|s| !s.shared) {
                *count.entry(file).or_default() += 1;
            }
        }
    }
    count.retain(|_, n| *n > 2);
    count
}

/// What tells the kind of a constant: the words of its name, and the one its text begins with.
fn kind(f: &Found) -> Vec<(bool, String)> {
    let (name, text) = f.shares.first().and_then(|s| s.split_once(" = ")).unwrap_or_default();
    let counts = |w: &String| w.len() > 1 && !weight::common(w);
    let text = plain::words(text);
    let begins = (text.len() > 1).then(|| text[0].clone()).filter(counts);
    plain::words(name).into_iter().filter(counts).map(|w| (true, w)).chain(begins.map(|w| (false, w))).collect()
}

/// The same file kept twice: its number is that of the first.
fn copies(project: &Project) -> BTreeMap<usize, usize> {
    // `app.js` and `app.cjs` are one file for two loaders.
    let name = |path: &str| {
        let file = path.rsplit('/').next().unwrap_or("").to_lowercase();
        ["cjs", "mjs", "js"].iter().find_map(|e| file.strip_suffix(e)).map_or(file.clone(), |f| format!("{f}js"))
    };
    let mut names = BTreeMap::<String, Vec<usize>>::new();
    for (n, f) in project.own().filter(|(_, f)| f.facts.words.len() > 7) {
        names.entry(name(&f.path)).or_default().push(n);
    }
    let mut out = BTreeMap::new();
    for list in names.into_values().filter(|l| l.len() > 1 && l.len() < 40) {
        for group in gather(list, |a, b| project.alike(*a, *b) >= 0.8).into_iter().filter(|g| g.len() > 1) {
            out.extend(group.iter().map(|n| (*n, group[0])));
        }
    }
    out
}

/// What two copies of a file both say is told once, of the file.
fn whole(project: &Project, found: Vec<Found>) -> Vec<Found> {
    let copies = copies(project);
    let mut groups = BTreeMap::<usize, Vec<Found>>::new();
    let mut out = Vec::new();
    for mut f in found {
        let files = files(&f);
        let of: BTreeSet<Option<&usize>> = files.iter().map(|n| copies.get(n)).collect();
        match of.first() {
            Some(Some(first)) if of.len() == 1 && files.len() > 1 => groups.entry(**first).or_default().push(f),
            _ => {
                // A place in the second copy of a file is not one more place.
                let kept: BTreeSet<usize> = files.iter().filter(|n| !copies.get(n).is_some_and(|c| files.iter().any(|o| o < n && copies.get(o) == Some(c)))).copied().collect();
                f.spots.retain(|s| kept.contains(&s.file));
                out.push(f);
            }
        }
    }
    for (first, list) in groups {
        let all: BTreeSet<usize> = list.iter().flat_map(files).collect();
        let spots = all.iter().map(|n| Spot { file: *n, lines: (1, project.files[*n].facts.lines.max(1)), name: String::new(), shared: true, local: false }).collect();
        let mut one = merge(list);
        one.proof = [one.joined as f32, one.shares.len() as f32, one.drift.len() as f32, copies.values().filter(|c| **c == first).count() as f32];
        out.push(Found { what: What::File, spots, topic: String::new(), done_by: None, way: 0, ..one });
    }
    out
}

/// One answer for each thing to do, without what another says better.
pub fn settle(project: &Project, mut found: Vec<Found>) -> Vec<Finding> {
    for f in &mut found {
        f.spots.sort();
        f.spots.dedup();
        if versions(project, &f.spots) {
            f.chance *= 0.4;
        }
    }
    let found = whole(project, found);
    // Nine dictionaries kept in the same two files are one thing to do.
    let found = join(found, 0.25, |f| {
        let sort = match f.what {
            What::Table | What::Query => f.what,
            What::Constant | What::Address => What::Constant,
            _ => return None,
        };
        (files(f).len() > 1).then(|| (sort, files(f)))
    });
    let hubs = hubs(&found);
    let hub = |f: &Found| files(f).into_iter().filter_map(|file| Some((*hubs.get(&file)?, file))).max();
    // Each of them must be worth telling: a list of trifles says nothing.
    // And of one kind: a screen that types a title, the name of a tool and that of
    // a table has three things to say, not one.
    let (listed, mut found): (Vec<Found>, Vec<Found>) = found.into_iter().partition(|f| f.what == What::Constant && hub(f).is_some());
    let kinds = gather_by(listed, |f| { let hub = hub(f); kind(f).into_iter().map(|k| (hub, k)).collect() }, |_, _| true);
    found.extend(kinds.into_iter().map(|list| merge_from(0.4, list)));
    // `status = 'READY'` here and `status = 'RUNNING'` there ask one table the
    // same way.
    found.sort_by(|a, b| b.chance.total_cmp(&a.chance).then_with(|| a.what.cmp(&b.what)).then_with(|| a.spots.cmp(&b.spots)));
    let mut all: Vec<Found> = Vec::new();
    let asked = |f: &Found| files(f).into_iter().filter(|_| !f.topic.is_empty()).map(|file| (f.topic.clone(), file)).collect();
    for group in gather_by(found, asked, |_, _| true) {
        all.push(merge(group));
    }
    // Three files with the same limits are met two by two.
    let (constants, mut all): (Vec<Found>, Vec<Found>) = all.into_iter().partition(|f| f.what == What::Constant);
    let named = |f: &Found| f.shares.iter().map(|s| plain::folded(s)).collect::<BTreeSet<_>>();
    type Named = (Found, BTreeSet<String>, BTreeSet<usize>);
    let constants: Vec<Named> = constants.into_iter().map(|f| (named(&f), files(&f), f)).map(|(names, files, f)| (f, names, files)).collect();
    let same = |(_, x, a): &Named, (_, y, b): &Named| !a.is_disjoint(b) && x.intersection(y).count() * 2 > x.len().min(y.len());
    let groups = gather_by(constants, |c| c.1.iter().cloned().collect(), same);
    all.extend(groups.into_iter().map(|group| merge(group.into_iter().map(|c| c.0).collect())));
    all.sort_by(|a, b| b.gain(project).total_cmp(&a.gain(project)).then_with(|| a.what.cmp(&b.what)).then_with(|| a.spots.cmp(&b.spots)));
    let mut kept: Vec<Found> = Vec::new();
    // Where each of them is, by file.
    let mut at: HashMap<usize, Vec<(Lines, usize)>> = HashMap::new();
    for f in all {
        let over = |s: &Spot, of: &Lines| s.lines.0 <= of.1 && of.0 <= s.lines.1;
        let holds = |s: &Spot| at.get(&s.file).into_iter().flatten().filter(|(of, _)| over(s, of)).map(|(_, k)| *k).collect::<BTreeSet<_>>();
        let Some((first, rest)) = f.spots.split_first() else { continue };
        let mut told = holds(first);
        for s in rest {
            if told.is_empty() {
                break;
            }
            let here = holds(s);
            told.retain(|k| here.contains(k));
        }
        if told.is_empty() {
            f.spots.iter().for_each(|s| at.entry(s.file).or_default().push((s.lines, kept.len())));
            kept.push(f);
        }
    }
    crate::parallel(kept, |f| say::finding(project, f))
}
