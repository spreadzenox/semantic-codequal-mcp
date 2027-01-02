//! What is told of a finding: what its places share, and where to say it once.
use crate::plain::short;
use crate::project::{apart, Finding, Found, Place, Project, Spot, What};
use crate::weight;

/// Things named in full.
const SHOWN: usize = 12;
const DRIFTS: usize = 12;
/// Lines between two constants of one place.
const NEAR: u32 = 5;

pub fn finding(project: &Project, found: Found) -> Finding {
    let home = home(project, &found);
    let numbers = crate::measure::measure(project, &found);
    let mut places: Vec<(usize, Place)> = Vec::new();
    for s in &found.spots {
        match places.last_mut() {
            // Constants one under the other are one place to read.
            Some((file, last)) if found.joined > 1 && found.what == What::Constant && *file == s.file && s.lines.0 <= last.lines.1 + NEAR => last.lines.1 = last.lines.1.max(s.lines.1),
            _ => places.push((s.file, Place { path: project.files[s.file].path.clone(), name: s.name.clone(), lines: s.lines })),
        }
    }
    // The first keys of the first of nine tables say nothing of the others: their
    // names do.
    let shares = if found.joined > 1 && found.what == What::Table { &names(&found.spots) } else { &found.shares };
    Finding {
        what: found.what,
        joined: match found.what {
            // One answer may hold a table twice, by its keys and by its values.
            What::Table if found.joined > 1 => found.spots.iter().map(|s| found.spots.iter().filter(|o| o.file == s.file).count()).max().unwrap_or(1),
            _ => shares.len().min(found.joined),
        },
        places: places.into_iter().map(|p| p.1).collect(),
        shared: shares.len(),
        shares: shares.iter().take(SHOWN).map(|s| short(s, 120)).collect(),
        drift: found.drift.iter().take(DRIFTS).map(|d| short(d, 300)).collect(),
        chance: found.chance.clamp(0.01, 0.97),
        home,
        variants: found.variants,
        numbers,
    }
}

/// The names of these places, each once.
fn names(spots: &[Spot]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    spots.iter().filter(|s| !s.name.is_empty() && seen.insert(s.name.as_str())).map(|s| s.name.clone()).collect()
}

/// The same table in functions that treat it otherwise: told for the table only.
fn differ(project: &Project, spots: &[Spot]) -> Option<String> {
    let arounds: Vec<&str> = spots
        .iter()
        .map(|s| project.files[s.file].facts.tables.iter().find(|t| t.lines == s.lines && t.name == s.name).map_or("", |t| t.around.as_str()))
        .collect();
    if spots.len() < 2 || arounds.iter().any(|a| a.is_empty()) || arounds.iter().all(|a| *a == arounds[0]) {
        return None;
    }
    let other = arounds.iter().position(|a| *a != arounds[0])?;
    let mut parts: Vec<String> = Vec::new();
    for (i, around) in arounds.iter().enumerate() {
        let part = if i == 0 { fragment(around, arounds[other]) } else { fragment(around, arounds[0]) };
        if !part.is_empty() && !parts.contains(&part) {
            parts.push(part);
        }
    }
    if parts.len() < 2 {
        return None;
    }
    let shown: Vec<String> = parts.iter().map(|p| format!("`{p}`")).collect();
    Some(format!("the table is the same; the functions around it differ: {}", shown.join(" / ")))
}

/// Words and signs of a text, each run together. A quote is its own run:
/// `""` is not the closers after it.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut kind = 0u8;
    for c in text.chars() {
        if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            kind = 0;
            continue;
        }
        let now = if c.is_alphanumeric() || matches!(c, '_' | '$') {
            1
        } else if matches!(c, '"' | '\'' | '`') {
            2
        } else {
            3
        };
        if !cur.is_empty() && now != kind {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(c);
        kind = now;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Where `base` differs from `other`, with one word each side.
fn fragment(base: &str, other: &str) -> String {
    let (a, b) = (tokens(base), tokens(other));
    if a == b {
        return String::new();
    }
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let shown = |from: usize, to: usize| a[from..to].join(" ");
    let from = pre.saturating_sub(1).min(a.len());
    let to = (a.len() - suf + 1).min(a.len()).max(from);
    let part = shown(from, to);
    if part.len() > 64 {
        let from = pre.min(a.len());
        shown(from, (a.len() - suf).max(from).min(a.len()))
    } else {
        part
    }
}

/// Folders and files whose place is to be imported by the others.
fn common(path: &str) -> i32 {
    let lower = path.to_lowercase();
    let has = |words: &[&str]| lower.split(['/', '.', '_', '-']).any(|p| words.contains(&p)) as i32;
    2 * has(&["constants", "const", "config", "settings", "schema", "schemas", "shared", "common", "types", "enums", "paths", "core", "domain", "models", "model", "lib", "defaults"]) + has(&["utils", "util", "helpers", "base"])
        - 2 * has(&["pages", "views", "scripts", "script", "bin", "cli", "main", "wizard", "components", "routes", "static", "screens"])
}

/// A test kit, or the entry of a program: production code imports from
/// neither.
fn borrowed(path: &str) -> bool {
    const KITS: &[&str] = &["testkit", "test-utils", "testutils", "testutil", "test-util", "test_utils", "test_util"];
    let lower = path.to_lowercase();
    let file = lower.rsplit('/').next().unwrap_or("");
    let parts: Vec<&str> = lower.split('/').collect();
    let kit = parts.iter().any(|p| KITS.contains(p)) || file.split('.').next().is_some_and(|s| KITS.contains(&s));
    let entry = file.starts_with("main.") || (parts.windows(2).any(|w| w[0] == "src" && w[1] == "bin") && file.ends_with(".rs"));
    kit || entry
}

/// Whether the spots are in languages that share no build: families are
/// languages whose functions call each other as they are, and a file of data
/// shares its build only with its own format.
fn unlike(project: &Project, spots: &[Spot]) -> bool {
    let keys: std::collections::BTreeSet<String> = spots
        .iter()
        .map(|s| match project.family(s.file) {
            Some(lang) => lang.word().to_owned(),
            None => match project.files[s.file].path.rsplit('.').next().unwrap_or("") {
                "yml" => "yaml".to_owned(),
                other => other.to_owned(),
            },
        })
        .collect();
    keys.len() > 1
}

/// The first key two tables hold with different values, as the finder writes it.
fn apart_key(drift: &[String]) -> Option<String> {
    drift.iter().find_map(|d| {
        let rest = d.strip_prefix('`')?;
        let (key, after) = rest.split_once('`')?;
        (!key.is_empty() && after.starts_with(" is `")).then(|| key.to_owned())
    })
}

/// Where to say it once. `None` when nothing proves it: a wrong name costs more
/// than none.
fn home(project: &Project, found: &Found) -> Option<String> {
    let path = |s: &Spot| project.files[s.file].path.as_str();
    let at = |s: &Spot| format!("`{}` in {}:{}", s.name, path(s), s.lines.0);
    let any_good = found.spots.iter().any(|s| !borrowed(path(s)));
    // A place the others cannot import without turning their dependencies
    // around is never advised: a program imports only itself and what it
    // depends on. Without a manifest on a side, nothing says otherwise.
    let importable = |s: &Spot| found.spots.iter().all(|o| o.file == s.file || !project.known(o.file, s.file) || project.can_import(o.file, s.file));
    // The source of a program before what stands aside from it: scripts,
    // benches, examples, tests and tools are imported by nobody in `src/`.
    let production = |s: &Spot| project.speaks(s.file) && !project.aside[s.file];
    // Between languages that share no build, nothing can be taken from the other side.
    let unlike = unlike(project, &found.spots);
    if let Some(done) = &found.done_by {
        if any_good && borrowed(path(done)) {
            return None;
        }
        if importable(done) && !unlike {
            return Some(format!("{} already does it: the others can call it", at(done)));
        }
    }
    if found.apart {
        return None;
    }
    // The names of queries are those of their results; two functions that hold one
    // rule, or read one setting, do other things too.
    if matches!(found.what, What::Query | What::File | What::Resource | What::Rule) {
        return None;
    }
    // Two functions hold the same table but treat it otherwise: unifying them changes what they give.
    if found.what == What::Table {
        if let Some(said) = differ(project, &found.spots) {
            return Some(said);
        }
    }
    if unlike {
        return Some("the same value in two languages: change them together".into());
    }
    // A key in both with another value: keeping one would lose that apart.
    if found.what == What::Table {
        if let Some(key) = apart_key(&found.drift) {
            return Some(format!("they are already apart on `{key}`: decide whether it is meant before keeping one"));
        }
    }
    let one_file = apart(&found.spots) == 1;
    // Nothing can import what a page holds.
    let mut able: Vec<(usize, &Spot)> = found.spots.iter().filter(|s| s.shared && (one_file || !sci_langs::is_page(path(s))) && (!any_good || !borrowed(path(s))) && (weight::name(&s.name) > 0.2 || crate::read::screaming(&s.name))).map(|s| (project.users(s.file, &s.name), s)).collect();
    able.retain(|(_, s)| importable(s));
    if able.iter().any(|(_, s)| production(s)) {
        able.retain(|(_, s)| production(s));
    }
    if one_file {
        let [(_, only)] = able[..] else { return None };
        return Some(format!("keep {}, and use it below", at(only)));
    }
    if able.is_empty() && found.joined == 1 {
        // None can be imported as it stands: the best one, made visible, could be.
        let mut candidates: Vec<&Spot> = found.spots.iter().filter(|s| !sci_langs::is_page(path(s)) && (!any_good || !borrowed(path(s))) && (weight::name(&s.name) > 0.2 || crate::read::screaming(&s.name))).collect();
        let had = !candidates.is_empty();
        candidates.retain(|s| importable(s));
        if had && candidates.is_empty() {
            return Some("write it once where both can read it".into());
        }
        if candidates.iter().any(|s| production(s)) {
            candidates.retain(|s| production(s));
        }
        // A name inside a function, a local or one ending in `()`, cannot be
        // imported: a name of its own is said, when there is one.
        let best = candidates
            .iter()
            .filter(|s| !s.name.ends_with("()") && !s.local)
            .max_by_key(|s| (project.users(s.file, &s.name), common(path(s)) > 1, std::cmp::Reverse(s.lines.0)))
            .or_else(|| candidates.iter().filter(|s| !s.name.ends_with("()")).max_by_key(|s| (project.users(s.file, &s.name), common(path(s)) > 1, std::cmp::Reverse(s.lines.0))))
            .or_else(|| candidates.iter().max_by_key(|s| (project.users(s.file, &s.name), common(path(s)) > 1, std::cmp::Reverse(s.lines.0))))?;
        if borrowed(path(best)) {
            return Some("give it a name in one place".into());
        }
        if best.local || best.name.ends_with("()") {
            return Some(format!("give it a name in {} and use it in {}", path(best), if found.spots.len() > 2 { "each" } else { "both" }));
        }
        return Some(format!("make `{}` visible in {}:{} and use it there", best.name, path(best), best.lines.0));
    }
    // Others already take it from there, more than from any other place.
    let mut files = std::collections::BTreeMap::<usize, (usize, bool)>::new();
    for (users, s) in &able {
        let file = files.entry(s.file).or_default();
        file.0 += users;
        file.1 |= common(path(s)) > 1 || project.data(s.file);
    }
    let most = files.values().map(|f| f.0).max()?;
    let used: Vec<usize> = files.iter().filter(|(_, f)| f.0 == most && most > 0).map(|(n, _)| *n).collect();
    let meant: Vec<usize> = files.iter().filter(|(_, f)| f.1).map(|(n, _)| *n).collect();
    let file = match (&used[..], &meant[..]) {
        ([one], _) => *one,
        // The only one that has a name to take it by.
        _ if files.len() == 1 => *files.keys().next()?,
        // Used as much, or by nobody: the one made for that.
        (_, [one]) if used.is_empty() || used.contains(one) => *one,
        _ => return None,
    };
    able.retain(|(_, s)| s.file == file);
    // A file that holds one of five is not where the five are.
    if found.joined > 1 && able.len() * 2 <= found.joined {
        return None;
    }
    let (_, best) = able.into_iter().max_by_key(|(users, s)| (*users, std::cmp::Reverse(s.lines.0)))?;
    let families: std::collections::BTreeSet<_> = found.spots.iter().map(|s| project.family(s.file)).collect();
    let (kept, it) = if found.joined > 1 { (format!("keep them in {}", path(best)), "them") } else { (format!("keep {}", at(best)), "it") };
    Some(if families.len() == 1 {
        format!("{kept}, and import {it} elsewhere")
    } else {
        "the same value in two languages: change them together".into()
    })
}
