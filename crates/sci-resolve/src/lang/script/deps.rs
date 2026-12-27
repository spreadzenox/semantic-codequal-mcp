//! The declarations of the installed packages, followed from what is imported.
use super::config::{self, PACKAGE, TYPES};
use super::{bare, filled, join, package, package_of};
use crate::unit::{Ex, Unit};
use crate::Packages;
use sci_uast::Op;
use std::collections::{HashMap, HashSet, VecDeque};

/// A project that asks for more has no use for the rest.
const MOST: usize = 5000;

pub fn installed(units: &[Unit], packages: &Packages) -> Vec<Unit> {
    let open = packages.open;
    let mut own: HashSet<&str> = HashSet::new();
    let mut todo: VecDeque<(String, String)> = VecDeque::new();
    for unit in units.iter().filter(|u| u.manifest) {
        let dir = dir(&unit.path);
        for (fact, _) in &unit.exports {
            if let Some(name) = fact.strip_prefix(PACKAGE) {
                own.insert(package(name));
            } else if let Some(name) = fact.strip_prefix(TYPES) {
                todo.push_back((dir.clone(), name.to_owned()));
            }
        }
        for name in &unit.stars {
            // Names that are global once the package is there.
            match name.strip_prefix("@types/") {
                Some(name) => todo.push_back((dir.clone(), name.to_owned())),
                None => todo.push_back((dir.clone(), format!("{name}/globals"))),
            }
        }
    }
    for unit in units.iter().filter(|u| !u.library) {
        for name in unit.uses.iter().filter(|n| !n.starts_with('.')) {
            todo.push_back((dir(&unit.path), name.to_string()));
        }
    }
    let mut asked: HashSet<(String, String)> = HashSet::new();
    let mut manifests: HashMap<String, Option<usize>> = HashMap::new();
    let mut loaded: HashSet<String> = HashSet::new();
    let mut out: Vec<Unit> = Vec::new();
    while let Some((from, written)) = todo.pop_front() {
        if out.len() > MOST {
            break;
        }
        if !asked.insert((from.clone(), written.clone())) {
            continue;
        }
        let mut places: Vec<Vec<String>> = Vec::new();
        if written.starts_with('.') {
            places.push(vec![join(&from, &written)]);
        } else {
            let name = package(&written);
            // Described apart, or by the project itself.
            if written.starts_with("node:") || matches!(name, "node" | "typescript") || own.contains(name) {
                continue;
            }
            let typed = name.trim_start_matches('@').replace('/', "__");
            for above in ancestors(&from) {
                for kind in [name.to_owned(), format!("@types/{typed}")] {
                    let home = join(above, &format!("node_modules/{kind}"));
                    let path = format!("{home}/package.json");
                    let found = *manifests.entry(home.clone()).or_insert_with(|| {
                        let text = open(&path)?;
                        let mut unit = config::read(&path, &text);
                        // Seen from where it is linked, read where it is.
                        moved(&mut unit, &home, &(packages.real)(&home));
                        out.push(unit);
                        Some(out.len() - 1)
                    });
                    let Some(found) = found else { continue };
                    for (fact, to) in &out[found].exports {
                        let (Some(pattern), Ex::Tuple(to)) = (fact.strip_prefix(PACKAGE), to) else { continue };
                        let to: Vec<String> = to.iter().filter_map(|p| if let Ex::Exact(Op::Str, p) = p { Some(p.to_string()) } else { None }).collect();
                        places.push(filled(pattern, &to, &written));
                    }
                }
            }
        }
        for place in places.iter().flatten() {
            if loaded.contains(place) {
                break;
            }
            let found = tries(place).into_iter().find_map(|path| open(&path).map(|text| (path, text)));
            let Some((path, text)) = found else { continue };
            loaded.insert(place.clone());
            if loaded.insert(path.clone()) || package_of(&path).is_none() {
                if let Some(unit) = packages.unit(&path, &text, None) {
                    for name in &unit.uses {
                        todo.push_back((dir(&path), name.to_string()));
                    }
                    out.push(unit);
                }
            }
            break;
        }
    }
    out
}

fn moved(manifest: &mut Unit, home: &str, real: &str) {
    if home == real {
        return;
    }
    for (_, places) in &mut manifest.exports {
        let Ex::Tuple(places) = places else { continue };
        let there = |place: &Ex| match place {
            Ex::Exact(Op::Str, path) if path.starts_with(home) => {
                Ex::Exact(Op::Str, format!("{real}{}", &path[home.len()..]).into())
            }
            other => other.clone(),
        };
        *places = places.iter().map(there).collect();
    }
}

fn tries(place: &str) -> Vec<String> {
    let mut out = Vec::new();
    if [".d.ts", ".d.mts", ".d.cts"].iter().any(|e| place.ends_with(e)) {
        out.push(place.to_owned());
    }
    for base in [bare(place), place] {
        for end in [".d.ts", ".d.mts", ".d.cts", "/index.d.ts"] {
            out.push(format!("{base}{end}"));
        }
    }
    out
}

fn dir(path: &str) -> String {
    path.rsplit_once('/').map_or("", |(d, _)| d).to_owned()
}

/// `a/b`, `a`, then the root.
fn ancestors(dir: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(dir), |d| (!d.is_empty()).then(|| d.rsplit_once('/').map_or("", |(up, _)| up)))
}
