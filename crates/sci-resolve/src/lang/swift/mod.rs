//! Swift: read and linked apart from the other languages. A type is the sum of
//! its declaration and of its extensions, wherever they are; what a protocol adds
//! belongs to whoever conforms to it; an overload is chosen by the names of its
//! arguments, then by their types, and a closure is typed by whoever takes it.
//! `link` does the part of that work that names the target of a call; what it
//! cannot tell stays unknown, or one of the overloads that remain.
pub mod form;
pub mod link;
pub mod read;
mod types;
mod world;

use crate::rules::{Bare, Rules, BASE};
use sci_uast::Lang;

pub const RULES: Rules = Rules {
    lang: Lang::Swift,
    implicit_this: true,
    fixed_types: true,
    shared_module: true,
    bare_import: Bare::Star,
    constructors: &["init"],
    invoke: "callAsFunction",
    index: "subscript",
    builtins: "Swift",
    natives: [
        "Swift.String",
        "Swift.Int",
        "Swift.Double",
        "Swift.Bool",
        "Swift.UInt8",
        "Swift.Array",
        "Swift.Dictionary",
        "Swift.Set",
        "Swift.Sequence",
        "",
    ],
    ..BASE
};

/// The module of a file. The package manager gives a folder to each one; an
/// application is one module, its tests another.
pub fn module_of(path: &str, library: bool) -> &str {
    let mut parts = path.split('/').peekable();
    if library {
        return parts.next().unwrap_or("");
    }
    if path.rsplit('/').next().is_some_and(|f| f == "Package.swift" || f.starts_with("Package@")) {
        return path;
    }
    let mut out = "";
    while let Some(part) = parts.next() {
        let Some(next) = parts.peek() else { break };
        if matches!(part, "Sources" | "Source" | "Tests" | "Pods" | "Plugins" | "Benchmarks" | "Examples") && !next.ends_with(".swift") {
            return next;
        }
        if part.ends_with("Tests") {
            out = part;
        }
    }
    out
}
