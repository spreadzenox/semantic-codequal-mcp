//! The packages installed next to a project, read as far as it uses them.
//!
//! A dependency brings its own dependencies: reading everything that is
//! installed costs minutes. TypeScript follows what is imported, file by file.
//! Elsewhere the linker knows which modules it missed: those are read and it
//! starts again, until it misses nothing that exists.
use crate::rules::{self, Rules};
use crate::unit::Unit;
use crate::{lang, Answer, Project};
use sci_uast::Tree;
use std::collections::HashSet;

/// A module costs its place in memory: a runaway library stops here.
const MODULES: usize = 3000;

/// Where they are read from.
pub struct Packages<'a> {
    /// The text of a file, by its path in the project or in a directory of packages.
    pub open: &'a dyn Fn(&str) -> Option<String>,
    /// Where a directory of a package is, once its links are followed: pnpm keeps
    /// each package next to its own dependencies, and links to it.
    pub real: &'a dyn Fn(&str) -> String,
    pub parse: &'a dyn Fn(&str, &str) -> Option<Tree>,
}

impl Packages<'_> {
    pub(crate) fn unit(&self, path: &str, text: &str, module: Option<&str>) -> Option<Unit> {
        let tree = (self.parse)(path, text)?;
        let named = || (rules::of(tree.lang).module_of)(path, &HashSet::new());
        let module = module.map_or_else(named, str::to_owned);
        Some(crate::read(&tree, text, path, &module, true))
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
        self.resolve()
    }

    fn add(&mut self, new: Vec<Unit>) {
        if !new.is_empty() {
            let mut units = std::mem::take(&mut self.units);
            units.extend(new);
            *self = Self::new(units);
        }
    }
}
