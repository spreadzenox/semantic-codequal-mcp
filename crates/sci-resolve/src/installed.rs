//! The packages installed next to a project, read as far as it uses them.
//!
//! A dependency brings its own dependencies: reading everything that is
//! installed costs minutes. TypeScript follows what is imported, file by file.
//! Elsewhere the linker knows which modules it missed: those are read and it
//! starts again, until it misses nothing that exists.
use crate::rules::{self, Rules};
use crate::unit::{Name, Unit};
use crate::{lang, Answer, Project};
use sci_uast::Tree;
use std::collections::{BTreeSet, HashMap, HashSet};

/// A module costs its place in memory: a runaway library stops here.
const MODULES: usize = 3000;

/// Times the calls of Java and Kotlin are read again for the classes they miss.
const ROUNDS: usize = 4;

/// Where they are read from.
pub struct Packages<'a> {
    /// The text of a file, by its path in the project or in a directory of packages.
    pub open: &'a dyn Fn(&str) -> Option<String>,
    /// Where a directory of a package is, once its links are followed: pnpm keeps
    /// each package next to its own dependencies, and links to it.
    pub real: &'a dyn Fn(&str) -> String,
    pub parse: &'a dyn Fn(&str, &str) -> Option<Tree>,
    /// Java and Kotlin: the declarations of these classes, and of what they need,
    /// but for those known; a name and its text. `a.b.*` is a package.
    pub classes: &'a dyn Fn(&[String], &dyn Fn(&str) -> bool) -> Vec<(String, String)>,
}

impl Packages<'_> {
    pub(crate) fn unit(&self, path: &str, text: &str, module: Option<&str>) -> Option<Unit> {
        let tree = (self.parse)(path, text)?;
        let named = || (rules::of(tree.lang).module_of)(path, &HashSet::new());
        let module = module.map_or_else(named, str::to_owned);
        Some(crate::read(&tree, text, path, &module, true))
    }

    /// The declarations of a compiled class.
    fn class(&self, path: &str, text: &str) -> Option<Unit> {
        let mut unit = self.unit(path, text, None)?;
        for f in &mut unit.functions {
            if text.get(f.span.0 as usize..).is_some_and(|t| t.starts_with("protected ")) {
                f.flags |= lang::jvm::PROTECTED;
            }
        }
        Some(unit)
    }

    /// The module `name`, from the first file that may hold it.
    fn module(&self, name: &str, places: &[Rules]) -> Option<Unit> {
        // A name read in a file: it must not lead out of the packages.
        if !name.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c == '_' || c.is_alphanumeric())) {
            return None;
        }
        let mut paths = places.iter().flat_map(|r| (r.places)(name));
        let (path, text) = paths.find_map(|path| (self.open)(&path).map(|text| (path, text)))?;
        self.unit(&path, &text, Some(name))
    }
}

impl Project {
    /// `resolve`, with the installed packages as libraries.
    pub fn resolve_with(&mut self, packages: &Packages) -> Vec<Vec<Answer>> {
        let own: HashSet<_> = self.units.iter().filter(|u| !u.library).map(|u| u.lang).collect();
        let places: Vec<Rules> =
            own.into_iter().map(rules::of).filter(|r| !(r.places)("a").is_empty()).collect();
        self.add(lang::script::deps::installed(&self.units, packages));
        let (mut asked, mut found) = (HashSet::new(), 0);
        // As deep as re-exports and base classes lead from what the project names.
        for _ in 0..if places.is_empty() { 0 } else { 12 } {
            let missed = self.missed().into_iter().filter(|name| asked.insert(name.clone()));
            let new = missed.filter_map(|name| packages.module(&name, &places));
            let new: Vec<Unit> = new.take(MODULES - found).collect();
            if new.is_empty() {
                break;
            }
            found += new.len();
            self.add(new);
        }
        self.add_classes(packages);
        self.resolve()
    }

    /// What the files of Java and Kotlin import, then what reading them asks
    /// for: the type a method gives is known once its class is.
    fn add_classes(&mut self, packages: &Packages) {
        use lang::jvm::link::{imported, missed, open_packages};
        let (mut asked, mut wanted) = (HashSet::new(), imported(&self.units));
        // A second description of their functions would make two of each.
        let open = open_packages(&self.units);
        // What each file missed the last time it was read.
        let mut before: HashMap<u32, BTreeSet<Name>> = HashMap::new();
        for round in 0..ROUNDS {
            wanted.retain(|name| asked.insert(name.clone()));
            if wanted.is_empty() {
                break;
            }
            let jvm = self.units.iter().filter(|u| u.jvm.is_some());
            let known: HashSet<&str> = jvm.flat_map(|u| u.classes.iter().map(|c| &*c.path)).collect();
            let is = |name: &str| known.contains(name) || name.strip_suffix(".*").is_some_and(|p| open.contains(p));
            let texts = (packages.classes)(&wanted, &is);
            let new: Vec<Unit> = texts.iter().filter_map(|(path, text)| packages.class(path, text)).collect();
            if new.is_empty() {
                break;
            }
            let given: HashSet<Name> = new.iter().flat_map(|u| u.classes.iter().map(|c| c.path.clone())).collect();
            self.add(new);
            // A file that misses none of the new classes has nothing more to ask.
            let again = |u: u32| round == 0 || before.get(&u).is_some_and(|m| m.iter().any(|n| given.contains(n)));
            let now = missed(self, &again);
            wanted = now.iter().flat_map(|(_, m)| m.iter().map(|n| n.to_string())).collect();
            wanted.sort_unstable();
            before.extend(now);
        }
    }

    fn add(&mut self, new: Vec<Unit>) {
        if !new.is_empty() {
            let mut units = std::mem::take(&mut self.units);
            units.extend(new);
            *self = Self::new(units);
        }
    }
}
