//! Who is called?
//!
//! `read` summarises one file, alone. `Project` puts the summaries together,
//! with those of the libraries when they are known, and names the target of
//! each call or says why it cannot.
pub mod doc;
mod installed;
mod lang;
mod link;
mod read;
pub mod rules;
pub mod unit;
pub mod written;

pub use installed::Packages;
pub use link::{Answer, Basis, Id, Project, Target, Why};
pub use read::read;

/// Is this a file that says how a project names its own modules?
pub fn is_manifest(name: &str) -> bool {
    [lang::go::MANIFEST, lang::rust::MANIFEST, lang::ruby::MANIFEST].contains(&name)
        || lang::csharp::is_manifest(name)
        || lang::script::config::wanted(name)
}

/// Such a file as a unit without code.
pub fn manifest(path: &str, text: &str) -> unit::Unit {
    match path.rsplit('/').next() {
        Some(lang::go::MANIFEST) => lang::go::manifest(path, text),
        Some(lang::rust::MANIFEST) => lang::rust::manifest(path, text),
        Some(lang::ruby::MANIFEST) => lang::ruby::manifest(path, text),
        Some(name) if lang::csharp::is_manifest(name) => lang::csharp::manifest(path, text),
        _ => lang::script::config::read(path, text),
    }
}

/// The signatures of a library, where no source of the language can carry them.
pub fn declarations(path: &str, text: &str) -> Option<unit::Unit> {
    path.ends_with(".rbs").then(|| lang::ruby::rbs::read(path, text))
}

/// The package that a file says the project is: nobody is their own library.
pub fn published(unit: &unit::Unit) -> Option<&str> {
    let file = unit.path.rsplit('/').next().unwrap_or("");
    let script = || unit.exports.iter().find_map(|(fact, _)| fact.strip_prefix(lang::script::config::PACKAGE));
    let crate_name = || Some(&*unit.rust.as_ref()?.manifest.as_ref()?.package).filter(|n| !n.is_empty());
    let module = || Some(&*unit.module).filter(|m| unit.lang == sci_uast::Lang::Python && !m.is_empty() && !m.contains('.'));
    file.strip_suffix(".gemspec").or_else(script).or_else(crate_name).or_else(module)
}

/// The other name a module of the project goes by, when it has one: Python takes
/// it from the folder the program is run from.
pub fn other_name(unit: &unit::Unit) -> Option<String> {
    let python = unit.lang == sci_uast::Lang::Python && !unit.library && !unit.manifest;
    python.then(|| lang::python::from_top(&unit.path)).filter(|name| *name != *unit.module && !name.is_empty())
}
