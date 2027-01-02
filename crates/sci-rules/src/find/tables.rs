//! Tables and sets of constants that agree on most of what they hold.
use crate::facts::{Lines, Made, Shape, Table};
use crate::read::NAMED;
use crate::plain;
use crate::project::{apart, chance, Found, Project, Spot, What};
use std::collections::{BTreeMap, BTreeSet};

/// A constant found in more tables than this leads nowhere.
const CROWD: usize = 60;

pub struct One<'a> {
    file: usize,
    table: &'a Table,
    /// Keys, each with its value, those that are constants.
    pub map: BTreeMap<&'a str, Option<&'a str>>,
    valued: usize,
}

impl<'a> One<'a> {
    pub fn new(file: usize, table: &'a Table) -> Self {
        let map: BTreeMap<&str, Option<&str>> = table.items.iter().map(|i| (i.key.as_str(), i.value.as_deref())).collect();
        Self { file, table, valued: map.values().flatten().count(), map }
    }

    fn spot(&self) -> Spot {
        Spot { file: self.file, lines: self.table.lines, name: self.table.name.clone(), shared: self.table.shared, local: self.table.local }
    }
}

/// What two tables have in common.
pub struct Pair {
    pub evidence: f32,
    agree: Vec<String>,
    /// Keys of one that the other does not have, and keys with two values.
    left: Vec<String>,
    right: Vec<String>,
    /// Keys in both, each with its value where sci can read it as a constant.
    differ: Vec<(String, Option<String>, Option<String>)>,
    /// Two lists with the same values in a different order, which may mean something.
    order: bool,
    /// A type against a list, or a list against pairs: not the same kind.
    kinds: bool,
    /// Two matches on the variants of enums that are not the same: their
    /// variant sets differ.
    variants: bool,
}

pub fn find(project: &Project) -> Vec<Found> {
    let mut all: Vec<One> = Vec::new();
    for (file, f) in project.own() {
        all.extend(f.facts.tables.iter().map(|t| One::new(file, t)).filter(|o| o.map.len() > 1));
    }
    let mut index = BTreeMap::<&str, Vec<usize>>::new();
    for (n, one) in all.iter().enumerate() {
        one.map.keys().for_each(|k| index.entry(k).or_default().push(n));
    }
    // Two files of data that look alike are two records of one kind.
    let json = |file: usize| project.files[file].path.ends_with(".json");
    let mut common = BTreeMap::<(usize, usize), usize>::new();
    for list in index.values().filter(|l| l.len() <= CROWD) {
        for (i, a) in list.iter().enumerate() {
            list[i + 1..].iter().for_each(|b| *common.entry((*a, *b)).or_default() += 1);
        }
    }
    let mut pairs: Vec<(usize, usize, Pair)> = common
        .into_iter()
        .filter(|((a, b), _)| !(json(all[*a].file) && json(all[*b].file)))
        .filter(|((a, b), n)| *n > 1 && !same_place(&all[*a], &all[*b]) && !entries(&all, *a, *b))
        .filter_map(|((a, b), _)| Some((a, b, compare(project, &all[a], &all[b])?)))
        .collect();
    pairs.sort_by(|a, b| b.2.evidence.total_cmp(&a.2.evidence).then_with(|| (a.0, a.1).cmp(&(b.0, b.1))));
    // Each table goes with the one it is most like, and with those already there.
    let mut group: BTreeMap<usize, usize> = BTreeMap::new();
    let mut heads: Vec<(usize, Vec<usize>)> = Vec::new();
    let like: BTreeSet<(usize, usize)> = pairs.iter().map(|p| (p.0, p.1)).collect();
    for (a, b, _) in &pairs {
        match (group.get(a).copied(), group.get(b).copied()) {
            (None, None) => {
                group.extend([(*a, heads.len()), (*b, heads.len())]);
                heads.push((*a, vec![*a, *b]));
            }
            (Some(g), None) | (None, Some(g)) => {
                let (new, head) = (if group.contains_key(a) { *b } else { *a }, heads[g].0);
                if like.contains(&(head.min(new), head.max(new))) {
                    group.insert(new, g);
                    heads[g].1.push(new);
                }
            }
            _ => {}
        }
    }
    heads.into_iter().filter_map(|(_, members)| tell(project, &all, members)).collect()
}

/// One inside the other, or two readings of the same lines.
fn same_place(a: &One, b: &One) -> bool {
    a.file == b.file && a.table.lines.0 <= b.table.lines.1 && b.table.lines.0 <= a.table.lines.1
}

/// Whether both are entries of one larger table: it repeats itself by nature.
fn entries(all: &[One], a: usize, b: usize) -> bool {
    let (x, y) = (&all[a], &all[b]);
    let around = |o: &One, lines: Lines| o.table.lines.0 <= lines.0 && lines.1 <= o.table.lines.1;
    // Tables of one file follow each other.
    let near = |n: usize| all[n].file == x.file;
    let first = (0..=a.min(b)).rev().take_while(|n| near(*n)).last().unwrap_or(a);
    x.file == y.file && (first..all.len()).take_while(|n| near(*n)).any(|n| n != a && n != b && around(&all[n], x.table.lines) && around(&all[n], y.table.lines))
}

fn tell(project: &Project, all: &[One], mut members: Vec<usize>) -> Option<Found> {
    members.sort_unstable();
    // The largest is what the others are compared with.
    let head = *members.iter().max_by_key(|m| (all[**m].map.len(), std::cmp::Reverse(**m)))?;
    let spots: Vec<Spot> = members.iter().map(|m| all[*m].spot()).collect();
    let mut drift = Vec::new();
    let (mut parted, mut ordered, mut variants) = (false, false, false);
    let mut written = 0;
    let mut best: Option<Pair> = None;
    for m in members.iter().filter(|m| **m != head) {
        let Some(pair) = compare(project, &all[head], &all[*m]) else { continue };
        // Every entry of this one, with its value, is in the head: a part of it, not the same table.
        let subset = pair.differ.is_empty() && pair.agree.len() == all[*m].map.len() && all[*m].map.len() < all[head].map.len()
            && !all[head].table.name.is_empty() && !all[*m].table.name.is_empty();
        if subset {
            drift.push(format!("{} of the {} entries of `{}` are written again in `{}`", all[*m].map.len(), all[head].map.len(), all[head].table.name, all[*m].table.name));
            parted = true;
        }
        let at = |n: usize| format!("{}:{}", project.files[all[n].file].path, all[n].table.lines.0);
        for (key, x, y) in &pair.differ {
            if let (Some(x), Some(y)) = (x, y) {
                if close(x, y) {
                    written += 1;
                    continue;
                }
            }
            let shown = |v: &Option<String>| v.as_deref().map_or_else(|| "not a constant here".to_owned(), |s| plain::short(s, 60));
            drift.push(format!("`{}` is `{}` in {} and `{}` in {}", plain::short(key, 40), shown(x), at(head), shown(y), at(*m)));
        }
        for (only, n) in [(&pair.left, head), (&pair.right, *m)] {
            if !subset && !only.is_empty() {
                let more = only.len().saturating_sub(6);
                let names = only.iter().take(6).map(|k| format!("`{}`", plain::short(k, 40))).collect::<Vec<_>>().join(", ");
                drift.push(format!("only in {}: {names}{}", at(n), if more > 0 { format!(" and {more} more") } else { String::new() }));
            }
        }
        ordered |= pair.order;
        variants |= pair.variants;
        parted |= pair.order || pair.kinds || pair.variants;
        if best.as_ref().is_none_or(|b| b.evidence < pair.evidence) {
            best = Some(pair);
        }
    }
    // The head may be a type: the lists are compared with each other too.
    if let Some(first) = members.iter().find(|m| all[**m].table.ordered) {
        ordered |= members.iter().any(|m| reordered(&all[*first], &all[*m]));
    }
    if ordered {
        parted = true;
        drift.push("same values, not in the same order: the order may mean something".to_owned());
    }
    if written > 0 {
        drift.push(format!("{written} differ by capitals, accents or signs alone"));
    }
    let best = best?;
    let files = apart(&spots);
    let mut sure = chance(best.evidence, 1.6);
    // The more places, the more likely one is forgotten.
    // Two options that go together everywhere are how a library is called.
    if best.agree.len() > 2 || best.differ.is_empty() && all[head].table.shape == Shape::Set {
        sure += (0.95 - sure) * 0.15 * (members.len() - 2).min(4) as f32;
    }
    // Three fields that a dozen records have are the form of those records.
    if members.len() > 12 && best.agree.len() < 4 {
        sure *= 0.6;
    }
    if files == 1 && members.len() < 3 {
        sure *= 0.85;
    }
    let spoken = |m: &usize| project.speaks(all[*m].file);
    let (data, code): (Vec<usize>, Vec<usize>) = members.iter().partition(|m| project.data(all[**m].file));
    // A program names the file it writes or reads: one of them is made from the other.
    let made = |d: &usize| code.iter().all(|c| project.mentions(all[*c].file, all[*d].file));
    if !data.is_empty() && data.iter().all(made) {
        sure *= 0.4;
    }
    // How a library is called, not what the project knows.
    if members.iter().filter(|m| all[**m].table.made == Made::Given).count() * 2 > members.len() {
        sure *= 0.5;
    }
    // The entries of a menu: each screen has its own.
    let menu = |m: &usize| plain::words(&all[*m].table.name).iter().any(|w| matches!(w.as_str(), "menu" | "menus" | "toolbar" | "nav" | "navigation" | "sidebar" | "breadcrumb" | "breadcrumbs" | "footer"));
    if members.iter().all(menu) {
        sure *= 0.5;
    }
    // The words of a command.
    if best.agree.iter().filter(|k| k.starts_with('-')).count() * 3 > best.agree.len() {
        sure *= 0.6;
    }
    if !members.iter().any(spoken) {
        sure *= 0.8;
    }
    // Files of data repeat what each of them needs.
    if members.iter().all(|m| project.data(all[*m].file)) {
        sure *= 0.5;
    }
    let (evidence, valued) = (best.evidence, all[head].valued as f32 / all[head].map.len() as f32);
    let agreed = best.agree.len() as f32 / (best.agree.len() + best.left.len() + best.right.len() + best.differ.len()) as f32;
    let given = members.iter().filter(|m| !matches!(all[**m].table.made, Made::Table | Made::Type)).count() as f32 / members.len() as f32;
    let mut shares = best.agree;
    shares.sort_by(|a, b| project.weight(b, files, 2).total_cmp(&project.weight(a, files, 2)).then_with(|| a.cmp(b)));
    Some(Found { what: What::Table, spots, shares, drift, chance: sure, done_by: None, apart: parted, topic: String::new(), joined: 1, least: 1.0, way: 0, variants, proof: [evidence, agreed, valued, given] })
}

/// Two lists that hold the same values in another order.
fn reordered(a: &One, b: &One) -> bool {
    let lists = |o: &One| o.table.shape == Shape::Set && o.table.ordered;
    let seq = |o: &One, other: &One| {
        let mut seen = BTreeSet::new();
        o.table.items.iter().map(|i| i.key.clone()).filter(|k| other.map.contains_key(k.as_str()) && seen.insert(k.clone())).collect::<Vec<_>>()
    };
    lists(a) && lists(b) && seq(a, b) != seq(b, a)
}

/// The same but for case, accents and signs: said twice, and already apart.
fn close(a: &str, b: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect::<String>();
    bare(a) == bare(b) && !bare(a).is_empty()
}

pub fn compare(project: &Project, a: &One, b: &One) -> Option<Pair> {
    // The `with:` inputs of two different actions are not one table: their
    // keys mean what each action says they mean.
    if a.table.name == "with" && b.table.name == "with" && project.data(a.file) && project.data(b.file) && !a.table.around.is_empty() && !b.table.around.is_empty() && a.table.around != b.table.around {
        return None;
    }
    let common: Vec<&str> = a.map.keys().filter(|k| b.map.contains_key(*k)).copied().collect();
    let files = if a.file == b.file { 1 } else { 2 };
    let weight = |text: &str| project.weight(text, files, common.len());
    let only = |x: &One, y: &One| x.map.keys().filter(|k| !y.map.contains_key(*k)).map(|k| (*k).to_owned()).collect::<Vec<_>>();
    let kind = |o: &One| if o.table.made == Made::Type { 0 } else if o.table.shape == Shape::Map { 2 } else { 1 };
    let order = reordered(a, b);
    // Matches on variants: their keys are written as the variants themselves.
    let variant = a.table.made == Made::Branches && b.table.made == Made::Branches && !common.is_empty() && common.iter().filter(|k| k.starts_with(NAMED)).count() * 2 > common.len();
    let mut out = Pair { evidence: 0.0, agree: Vec::new(), left: only(a, b), right: only(b, a), differ: Vec::new(), order, kinds: kind(a) != kind(b), variants: false };
    out.variants = variant && (!out.left.is_empty() || !out.right.is_empty());
    let least = a.map.len().min(b.map.len());
    let valued = a.valued * 2 > a.map.len() && b.valued * 2 > b.map.len();
    let columns = (a.table.shape == Shape::Columns) as u8 + (b.table.shape == Shape::Columns) as u8;
    if !valued {
        // Sets, or the keys of a table: they must hold nearly the same.
        let union = a.map.len() + b.map.len() - common.len();
        let apart = union - common.len();
        let keys = (a.table.shape == Shape::Map) as u8 + (b.table.shape == Shape::Map) as u8;
        // The keys of two records are the names of their fields.
        if common.len() < 3 && !(apart == 0 && common.len() == 2) || keys == 2 || columns > 0 {
            return None;
        }
        let share = common.len() as f32 / union as f32;
        let enough = match common.len() {
            ..=3 => apart == 0,
            4..=5 => apart <= 1,
            6..=9 => share >= 0.7,
            _ => share >= 0.5,
        };
        if !enough || keys == 1 && share < 0.85 {
            return None;
        }
        // An unnamed key is a field; a constant used as a key is written as one.
        let loud = |k: &&str| keys == 0 || k.contains(|c: char| !c.is_lowercase() && c != '_');
        // Names of constants: the compiler, or the reader, finds them all from
        // their definition. Two long lists of them are still two lists.
        let names = common.iter().filter(|k| k.starts_with(NAMED)).count();
        let branches = a.table.made == Made::Branches || b.table.made == Made::Branches;
        if names * 2 > common.len() && (branches || common.len() < 8) {
            return None;
        }
        // Numbers in a list have no names: a colour, a size, a key.
        let numbers = common.iter().filter(|k| k.parse::<f64>().is_ok()).count();
        if numbers * 2 > common.len() && (apart > 0 || !a.table.shared || !b.table.shared || a.file == b.file || common.len() < 4) {
            return None;
        }
        out.evidence = common.iter().filter(|k| loud(k)).map(|k| weight(k)).sum::<f32>() * 0.6 * share * if keys == 1 { 0.6 } else { 1.0 };
        out.agree = common.into_iter().map(str::to_owned).collect();
        return (out.evidence > 0.25).then_some(out);
    }
    let mut exact = 0;
    for key in &common {
        match (a.map[key], b.map[key]) {
            (Some(x), Some(y)) => {
                if x == y {
                    exact += 1;
                }
                if x == y || close(x, y) {
                    out.agree.push((*key).to_owned());
                    // A value that repeats its key says it once.
                    let says = if close(key, x) { 0.0 } else { weight(x) };
                    let flag = matches!(x, "true" | "false" | "null");
                    let field = a.table.made == Made::Record && b.table.made == Made::Record;
                    out.evidence += if flag || field { 0.1 } else { 0.45 } * weight(key) + 0.65 * says;
                }
                if x != y {
                    out.differ.push(((*key).to_owned(), Some(x.to_owned()), Some(y.to_owned())));
                }
            }
            // Nothing is known of two values that are no constants.
            (None, None) => {}
            // One that is a constant here and none there is not the same.
            (x, y) => out.differ.push(((*key).to_owned(), x.map(|s| s.to_owned()), y.map(|s| s.to_owned()))),
        }
    }
    let both = common.iter().filter(|k| a.map[**k].is_some() && b.map[**k].is_some()).count();
    let agreement = out.agree.len() as f32 / both.max(1) as f32;
    let cover = common.len() as f32 / least as f32;
    // A table created twice has one name.
    let twice = columns == 2 && a.table.name == b.table.name;
    if columns == 2 && !twice || out.agree.len() < 3 && !(out.agree.len() == 2 && least == 2 && agreement == 1.0) || agreement < 0.6 || cover < 0.6 {
        return None;
    }
    // Two matches whose values are not mostly equal as written, but by
    // capitals, accents or signs alone, are not one table.
    let branches = a.table.made == Made::Branches && b.table.made == Made::Branches;
    if branches && both > 0 && exact * 2 <= both {
        return None;
    }
    // The same from the first entry to the last.
    let whole = out.differ.is_empty() && agreement == 1.0 && common.len() == a.map.len() && common.len() == b.map.len();
    out.evidence *= agreement * cover * if out.agree.len() == 2 { 0.5 } else if whole { 1.4 } else { 1.0 };
    (out.evidence > 0.25).then_some(out)
}
