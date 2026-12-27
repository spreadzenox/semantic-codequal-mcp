//! TypeScript and JavaScript.
pub mod config;
pub mod deps;
pub mod link;
pub mod types;

use crate::rules::{Rules, BASE};
use sci_uast::Lang;
use std::collections::HashSet;

pub const RULES: Rules = Rules {
    lang: Lang::TypeScript,
    constructors: &["constructor"],
    module_of,
    ..BASE
};

const ENDS: &[&str] = &[".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"];

/// The path of the file without its extension; `a/index` stays apart from `a`.
fn module_of(path: &str, paths: &HashSet<&str>) -> String {
    let bare = bare(path);
    if let Some(inner) = bare.strip_suffix(".d") {
        // Next to what it describes, the declaration keeps its own name.
        let double = ENDS.iter().any(|e| paths.contains(format!("{inner}{e}").as_str()));
        return if double { bare.to_owned() } else { inner.to_owned() };
    }
    bare.to_owned()
}

fn bare(path: &str) -> &str {
    ENDS.iter().find_map(|e| path.strip_suffix(e)).unwrap_or(path)
}

/// `written` seen from the directory `dir`, without `.` nor `..`.
fn join(dir: &str, written: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    for part in written.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The package a file of a library belongs to, and the directory that sees it:
/// `a/node_modules/@types/jest/index.d.ts` is `jest`, seen from `a`.
fn package_of(path: &str) -> Option<(&str, String)> {
    let (dir, rest) = match path.strip_prefix("npm/") {
        Some(rest) => ("", rest),
        None => {
            let (dir, rest) = path.rsplit_once("node_modules/")?;
            (dir.trim_end_matches('/'), rest)
        }
    };
    Some((dir, untyped(package(rest))))
}

/// `@a/b/c` -> `@a/b`, `a/b` -> `a`.
fn package(written: &str) -> &str {
    let skip = if written.starts_with('@') { written.find('/').map_or(0, |i| i + 1) } else { 0 };
    written[skip..].find('/').map_or(written, |i| &written[..skip + i])
}

/// `@types/a__b` describes `@a/b`.
fn untyped(name: &str) -> String {
    match name.strip_prefix("@types/") {
        Some(name) => match name.split_once("__") {
            Some((scope, name)) => format!("@{scope}/{name}"),
            None => name.to_owned(),
        },
        None => name.to_owned(),
    }
}

/// `pattern` against `written`: what each place becomes.
fn filled(pattern: &str, places: &[String], written: &str) -> Vec<String> {
    let middle = match pattern.split_once('*') {
        Some((before, after)) => written.strip_prefix(before).and_then(|w| w.strip_suffix(after)),
        None => (pattern == written).then_some(""),
    };
    middle.map_or_else(Vec::new, |m| places.iter().map(|p| p.replacen('*', m, 1)).collect())
}
