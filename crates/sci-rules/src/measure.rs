//! What is measured of an answer to tell how often its owner would act on it.
//! The finders say why they believe it; what surrounds the places says the rest.
use crate::facts::Note;
use crate::project::{apart, Found, Project, Spot, What};
use crate::{plain, weight};
use std::collections::{BTreeMap, BTreeSet};

pub const NAMES: [&str; 79] = [
    "table", "constant", "pattern", "query", "address", "resource", "rule", "file", "way", "guess", "proof_a", "proof_b", "proof_c", "proof_d", "places", "files", "folders", "tops", "programs", "same_folder", "path_shared", "same_file_name",
    "stem_words_shared", "code_languages", "data_share", "told_data", "held", "held_same_name", "name_mean", "name_most", "names_unlike", "shared", "weight_mean", "weight_most", "weight_sum", "text_length", "numbers", "spaced", "shouted", "fields", "prefix", "holders_mean",
    "holders_least", "drift", "drift_share", "joined", "done_by", "users", "users_other", "imports", "alike", "words_least", "words_most", "span_least", "span_most", "span_ratio", "inside_least", "speaks", "project", "depth", "screens", "settings", "scripts", "python",
    "script", "go", "rust", "c", "csharp", "php_ruby", "java_swift", "one_file",
    "versions", "typed", "least_joined", "notes_same", "notes_name", "notes_both", "span_sum",
];
pub const FEATURES: usize = NAMES.len();

fn ratio(some: usize, all: usize) -> f32 {
    some as f32 / all.max(1) as f32
}

fn log(n: usize) -> f32 {
    (n as f32 + 1.0).ln()
}

/// Share of the parts of two paths, or of two lists of words, that are the same
/// from the start.
fn start<T: PartialEq>(a: &[T], b: &[T]) -> f32 {
    ratio(a.iter().zip(b).take_while(|(x, y)| x == y).count(), a.len().max(b.len()))
}

pub fn measure(project: &Project, f: &Found) -> [f32; FEATURES] {
    let mut out = [0f32; FEATURES];
    let mut at = 0;
    let mut put = |x: f32| {
        out[at] = x;
        at += 1;
    };
    let yes = |b: bool| f32::from(u8::from(b));
    for kind in [What::Table, What::Constant, What::Pattern, What::Query, What::Address, What::Resource, What::Rule, What::File] {
        put(yes(f.what == kind));
    }
    put(f32::from(f.way));
    put(f.chance);
    f.proof.iter().for_each(|p| put(*p));

    // Where they are.
    let files: Vec<usize> = f.spots.iter().map(|s| s.file).collect::<BTreeSet<_>>().into_iter().collect();
    let paths: Vec<Vec<&str>> = files.iter().map(|n| project.files[*n].path.split('/').collect()).collect();
    let folder = |p: &Vec<&str>| p[..p.len() - 1].join("/");
    let distinct = |of: &dyn Fn(&Vec<&str>) -> String| paths.iter().map(of).collect::<BTreeSet<_>>().len();
    put(log(f.spots.len()));
    put(log(files.len()));
    put(distinct(&folder) as f32);
    put(distinct(&|p| if p.len() > 1 { p[0].to_owned() } else { String::new() }) as f32);
    put(files.iter().map(|n| project.program(*n)).collect::<BTreeSet<_>>().len() as f32);
    let (first, last) = (&paths[0], &paths[paths.len() - 1]);
    put(yes(folder(first) == folder(last)));
    put(start(&first[..first.len() - 1], &last[..last.len() - 1]));
    put(yes(files.len() > 1 && first.last() == last.last()));
    let stem = |p: &Vec<&str>| plain::words(p.last().and_then(|f| f.split('.').next()).unwrap_or("")).into_iter().collect::<BTreeSet<String>>();
    let (a, b) = (stem(first), stem(last));
    put(if files.len() > 1 { ratio(a.intersection(&b).count(), a.union(&b).count()) } else { 1.0 });
    let languages: Vec<Option<sci_uast::Lang>> = files.iter().map(|n| project.family(*n)).collect();
    put(languages.iter().flatten().collect::<BTreeSet<_>>().len() as f32);
    put(ratio(languages.iter().filter(|l| l.is_none()).count(), files.len()));
    put(yes(languages.iter().all(Option::is_none)));

    // What they are called.
    put(ratio(f.spots.iter().filter(|s| s.shared).count(), f.spots.len()));
    let mut names = BTreeMap::<String, usize>::new();
    f.spots.iter().filter(|s| !s.name.is_empty()).for_each(|s| *names.entry(plain::folded(&s.name)).or_default() += 1);
    put(ratio(names.values().max().copied().unwrap_or(0), f.spots.len()));
    let says: Vec<f32> = f.spots.iter().map(|s| weight::name(&s.name)).collect();
    put(says.iter().sum::<f32>() / says.len() as f32);
    put(says.iter().copied().fold(0.0, f32::max));
    let words = |name: &str| plain::words(name).into_iter().collect::<BTreeSet<String>>();
    let (a, b) = (words(&f.spots[0].name), words(&f.spots[f.spots.len() - 1].name));
    put(1.0 - ratio(a.intersection(&b).count(), a.union(&b).count()));

    // What they hold.
    let said: Vec<&str> = f.shares.iter().map(|s| s.split_once(" = ").filter(|_| f.what == What::Constant).map_or(s.as_str(), |(_, v)| v)).collect();
    let weights: Vec<f32> = said.iter().map(|s| weight::text(s)).collect();
    let share = |of: &dyn Fn(&str) -> bool| ratio(said.iter().filter(|s| of(s)).count(), said.len());
    put(log(said.len()));
    put(weights.iter().sum::<f32>() / weights.len().max(1) as f32);
    put(weights.iter().copied().fold(0.0, f32::max));
    put(weights.iter().sum::<f32>().min(20.0));
    put(log(said.iter().map(|s| s.chars().count()).sum::<usize>() / said.len().max(1)));
    put(share(&|s| s.parse::<f64>().is_ok()));
    put(share(&|s| s.contains(' ')));
    put(share(&|s| s.len() > 1 && !s.contains(char::is_lowercase) && s.contains(char::is_uppercase)));
    // Names of fields: the same files read them as such.
    let used = |s: &str| files.iter().any(|n| project.files[*n].facts.uses.binary_search(&plain::number_of(s)).is_ok());
    put(share(&used));
    // `SQLITE_OK`, `SQLITE_BUSY`: the names of a library, or of a standard.
    let called: Vec<Vec<String>> = f.shares.iter().take(12).map(|s| plain::words(s.split(" = ").next().unwrap_or(s))).collect();
    put(if called.len() > 2 { ratio(called.iter().filter(|w| w.len() > 1 && w.first() == called[0].first()).count(), called.len()) } else { 0.0 });
    let holders: Vec<f32> = said.iter().map(|s| log(project.holders(s))).collect();
    put(holders.iter().sum::<f32>() / holders.len().max(1) as f32);
    put(holders.iter().copied().fold(f32::MAX, f32::min).min(9.0));

    put(log(f.drift.len()));
    put(ratio(f.drift.len(), f.drift.len() + f.shares.len()));
    put(log(f.joined));
    put(yes(f.done_by.is_some()));
    // Who takes it from one of them already.
    let mut users: Vec<usize> = f.spots.iter().filter(|s| s.shared && !s.name.is_empty()).take(12).map(|s| project.users(s.file, &s.name)).collect();
    users.sort_unstable_by(|a, b| b.cmp(a));
    put(log(users.first().copied().unwrap_or(0)));
    put(log(users.get(1).copied().unwrap_or(0)));
    let few = &files[..files.len().min(6)];
    put(yes(few.iter().any(|a| few.iter().any(|b| a != b && project.mentions(*a, *b)))));

    // The files themselves.
    let held = |n: usize| &project.files[n].facts.words;
    put(if files.len() > 1 { project.alike(files[0], files[files.len() - 1]) } else { 0.0 });
    put(log(files.iter().map(|n| held(*n).len()).min().unwrap_or(0)));
    put(log(files.iter().map(|n| held(*n).len()).max().unwrap_or(0)));
    let spans: Vec<usize> = f.spots.iter().map(|s| (s.lines.1 - s.lines.0) as usize + 1).collect();
    let (least, most) = (spans.iter().min().copied().unwrap_or(1), spans.iter().max().copied().unwrap_or(1));
    put(log(least));
    put(log(most));
    put(ratio(least, most));
    put(f.spots.iter().map(|s| ratio((s.lines.1 - s.lines.0) as usize + 1, project.files[s.file].facts.lines as usize)).fold(1.0, f32::min));
    put(ratio(files.iter().filter(|n| project.speaks(**n)).count(), files.len()));
    put(log(project.files.len()));
    put(paths.iter().map(Vec::len).max().unwrap_or(0) as f32);
    let kept_in = |words: &[&str]| ratio(paths.iter().filter(|p| p.iter().any(|part| part.to_lowercase().split(['.', '_', '-']).any(|w| words.contains(&w)))).count(), paths.len());
    put(kept_in(&["pages", "views", "view", "components", "component", "screens", "ui", "widgets", "templates", "static", "public", "frontend", "web"]));
    put(kept_in(&["config", "configs", "settings", "constants", "const", "schema", "schemas", "types", "defaults", "enums"]));
    put(kept_in(&["scripts", "script", "tools", "tool", "bin", "cli", "deploy", "ci", "github", "docker", "infra", "hack"]));
    let written = |list: &[&str]| yes(languages.iter().flatten().any(|l| list.contains(&l.word())));
    for list in [&["python"][..], &["typescript"], &["go"], &["rust"], &["c"], &["csharp"], &["php", "ruby"], &["java", "swift"]] {
        put(written(list));
    }
    put(yes(apart(&f.spots) == 1));
    // `matcher19.c` and `matcher20.c`, `User021` and `User023`: each version has its own.
    let bare = |s: &str| s.chars().filter(|c| !c.is_ascii_digit() && !matches!(c, '_' | '.' | '-')).collect::<String>();
    let version = |a: &str, b: &str| a != b && bare(a) == bare(b);
    let (one, two) = (&f.spots[0], &f.spots[f.spots.len() - 1]);
    put(yes(version(&project.files[one.file].path, &project.files[two.file].path) || version(&one.name, &two.name)));
    // Share of the constants that say what they are only by their type or number.
    put(share(&|s| weight::text(s) < 0.25));
    put(f.least);
    // What the comments beside each place say of the others.
    let notes = |s: &'_ Spot| project.files[s.file].facts.notes.iter().filter(|n| n.line + 8 > s.lines.0 && n.line < s.lines.1 + 3).collect::<Vec<_>>();
    let called = |s: &Spot| {
        let file = project.files[s.file].path.rsplit('/').next().and_then(|f| f.split('.').next()).unwrap_or("");
        [plain::number_of(&plain::folded(&s.name)), plain::number_of(&plain::folded(file))]
    };
    let few: Vec<(Vec<&Note>, [u32; 2])> = f.spots.iter().take(12).map(|s| (notes(s), called(s))).collect();
    let same = few.iter().any(|(n, _)| n.iter().any(|n| n.same));
    let named = few.iter().any(|(n, own)| few.iter().any(|(_, other)| other.iter().any(|o| !own.contains(o) && n.iter().any(|n| n.names.binary_search(o).is_ok()))));
    put(yes(same));
    put(yes(named));
    put(yes(same && named));
    put(log(spans.iter().sum::<usize>() - most));
    debug_assert_eq!(at, FEATURES);
    out
}
