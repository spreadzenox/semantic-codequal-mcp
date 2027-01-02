//! One setting of the process, read and understood in several files.
use crate::facts::Read;
use crate::project::{apart, chance, Found, Project, Spot, What};
use crate::{plain, weight};
use std::collections::{BTreeMap, BTreeSet};

/// Nodes of a function that does little more than read a setting.
const SMALL: u32 = 160;

pub fn find(project: &Project) -> Vec<Found> {
    // What the constants that hold names of variables say, in any file.
    let mut known = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (_, f) in project.own() {
        for n in &f.facts.named {
            known.entry(n.name.as_str()).or_default().insert(n.value.as_str());
        }
    }
    let mut by = BTreeMap::<&str, Vec<(usize, &Read)>>::new();
    for (file, f) in project.own() {
        for read in &f.facts.reads {
            let here = || f.facts.named.iter().find(|n| n.name == read.variable).map(|n| n.value.as_str());
            let there = || known.get(read.variable.as_str()).filter(|v| v.len() == 1).and_then(|v| v.first().copied());
            let name = if read.by_name { here().or_else(there) } else { Some(read.variable.as_str()) };
            if let Some(name) = name.filter(|n| n.len() > 2 && !weight::usual_variable(n)) {
                by.entry(name).or_default().push((file, read));
            }
        }
    }
    by.into_iter().filter_map(|(name, reads)| tell(project, name, &reads)).collect()
}

fn tell(project: &Project, variable: &str, reads: &[(usize, &Read)]) -> Option<Found> {
    let spot = |(file, r): &(usize, &Read)| Spot { file: *file, lines: r.lines, name: r.name.clone(), shared: r.size > 0, local: false };
    let mut spots: Vec<Spot> = reads.iter().map(spot).collect();
    spots.sort();
    spots.dedup();
    let files = apart(&spots);
    if files < 2 {
        return None;
    }
    let mut defaults = BTreeMap::<&str, &(usize, &Read)>::new();
    for r in reads {
        if let Some(d) = r.1.default.as_deref().filter(|d| !matches!(*d, "" | "null" | "undefined")) {
            defaults.entry(d).or_insert(r);
        }
    }
    let mut parsers = BTreeMap::<&str, BTreeSet<usize>>::new();
    for (file, r) in reads {
        for p in &r.parsers {
            parsers.entry(p).or_default().insert(*file);
        }
    }
    let parsed = parsers.values().map(BTreeSet::len).max().unwrap_or(0);
    let mut drift = Vec::new();
    if defaults.len() > 1 {
        drift.extend(defaults.iter().map(|(d, (file, r))| format!("without it, `{d}` in {}:{}", project.files[*file].path, r.lines.0)));
    }
    let evidence = weight::name(variable) * 0.35 * (files - 1) as f32 + 0.4 * parsed.saturating_sub(1) as f32 + 0.6 * f32::from(u8::from(!drift.is_empty()));
    // The function that does only this, says so in its name, and is called by others.
    let small = reads.iter().filter(|(_, r)| r.size > 0 && r.size < SMALL && r.others < 3 && !matches!(r.name.as_str(), "main" | "run" | "__init__" | "constructor"));
    let about = |r: &Read| {
        let own: Vec<String> = plain::words(&r.name).into_iter().filter(|w| w.len() > 2 && !weight::common(w)).collect();
        let said = own.iter().filter(|w| plain::words(variable).contains(w)).count();
        said > 0 && said * 2 >= own.len()
    };
    let used = small.filter(|(_, r)| about(r)).map(|(file, r)| (project.users(*file, &r.name), file, r)).filter(|u| u.0 > 0);
    let done_by = used.max_by_key(|(users, file, r)| (*users, std::cmp::Reverse(r.size), std::cmp::Reverse(**file))).map(|(_, file, r)| spot(&(*file, r)));
    let mut shares = vec![variable.to_owned()];
    shares.extend(parsers.iter().filter(|(_, f)| f.len() > 1).map(|(p, _)| format!("{p}()")));
    Some(Found { what: What::Resource, spots, shares, drift, chance: chance(evidence, 0.8), done_by, apart: false, topic: String::new(), joined: 1, least: 1.0, way: 0, variants: false, proof: [evidence, parsed as f32, defaults.len() as f32, weight::name(variable)] })
}
