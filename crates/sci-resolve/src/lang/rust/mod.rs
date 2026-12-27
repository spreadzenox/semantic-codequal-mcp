//! Rust: a type checker of its own, see `infer`.
mod expand;
pub mod hir;
mod infer;
pub mod link;
mod manifest;
pub mod read;
mod sigs;
mod solve;
mod ty;
pub mod types;
mod world;

pub use manifest::{manifest, MANIFEST};

use crate::rules::{Bare, Rules, BASE};
use sci_uast::Lang;
use std::collections::HashSet;

pub const RULES: Rules = Rules {
    lang: Lang::Rust,
    bare_import: Bare::Last,
    constructors: &["new"],
    builtins: "std.prelude",
    natives: [
        "std.str",
        "std.i32",
        "std.f64",
        "std.bool",
        "std.slice",
        "std.slice",
        "std.collections.HashMap",
        "std.collections.HashSet",
        "std.iter.Iterator",
        "std.fn",
    ],
    module_of,
    candidates,
    ..BASE
};

fn module_of(path: &str, _: &HashSet<&str>) -> String {
    let s = super::stem(path);
    let s = s.split_once("src/").map_or_else(
        || s.clone(),
        |(before, inner)| {
            let name = before
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("");
            let name = if name.is_empty() { "crate" } else { name };
            format!("{}/{inner}", name.replace('-', "_"))
        },
    );
    let s = ["/mod", "/lib", "/main"]
        .iter()
        .find_map(|e| s.strip_suffix(e))
        .map_or(s.clone(), str::to_owned);
    s.replace('/', ".")
}

fn candidates(module: &str, _: &str, written: &str) -> Vec<String> {
    let root = module.split('.').next().unwrap_or("");
    let up = module.rsplit_once('.').map_or(root, |(p, _)| p);
    let mut parts = written.splitn(2, '.');
    let (first, rest) = (parts.next().unwrap_or(""), parts.next());
    let base = match first {
        "crate" => root,
        "self" => module,
        "super" => up,
        _ => {
            return vec![
                written.to_owned(),
                format!("{module}.{written}"),
                format!("{root}.{written}"),
            ]
        }
    };
    vec![rest.map_or(base.to_owned(), |r| format!("{base}.{r}"))]
}
