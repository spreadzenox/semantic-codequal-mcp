//! Code of somebody else that a project holds in its own folders: a library copied
//! whole with its licence, a file that carries the rights of another. It is searched
//! for names, never compared, told as unused nor changed: the next version of the
//! library would bring it back.
use crate::{files, parallel, store, Engine, State};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Lines of the head of a file, where its rights are.
const HEAD: usize = 30;
/// Bytes of a file that may hold them, after which nothing is read.
const START: usize = 6000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Theirs {
    /// Each with its `/`.
    folders: Vec<String>,
    files: HashSet<String>,
}

impl Theirs {
    #[must_use]
    pub fn holds(&self, path: &str) -> bool {
        self.files.contains(path) || self.folders.iter().any(|f| path.starts_with(f.as_str()))
    }

    /// `names`: every file of the project. `code`: what is known of each file of code.
    /// `text`: that of one of `names`, which is a notice (see [`notice`]).
    pub fn of(names: &[String], code: &[Option<Head>], text: impl Fn(&str) -> Option<String>) -> Self {
        let top = |start: &[&str]| -> Vec<String> { names.iter().filter(|n| !n.contains('/') && start.iter().any(|s| n.to_ascii_lowercase().starts_with(s))).filter_map(|n| text(n)).collect() };
        let licences = top(&["licen", "copying"]);
        let mut own: BTreeSet<String> = licences.iter().flat_map(|t| t.lines()).flat_map(holder).collect();
        // A notice speaks first of the project, then of what it holds of others.
        own.extend(top(&["notice", "copyright"]).iter().filter_map(|t| t.lines().map(holder).find(|h| !h.is_empty())).flatten());
        let named = !own.is_empty();
        // What a project says of itself; where its licence names nobody, its first page too.
        own.extend(names.iter().filter(|n| manifest(n) && !n.contains('/')).filter_map(|n| text(n)).flat_map(|t| authors(&t)));
        if !named {
            own.extend(top(&["readme"]).iter().chain(&licences).flat_map(|t| words(t).collect::<Vec<_>>()));
        }
        let mut folders = folders(names, named.then_some(&own), &text);
        let inside = |path: &str| folders.iter().any(|f| path.starts_with(f.as_str()));
        let all_heads: Vec<&Head> = code.iter().flatten().collect();
        let code: Vec<&Head> = code.iter().flatten().filter(|h| !inside(&h.path)).collect();
        let ours = |holder: &[String]| holder.iter().any(|w| own.contains(w));
        let mut found: HashSet<String> = signed(&code, ours);
        let composers: Vec<String> = names.iter().filter(|n| n.ends_with("composer.json")).filter_map(|n| text(n)).collect();
        found.extend(spaces(&code, &composers));
        let single = licences.iter().map(|t| t.to_lowercase()).all(|n| !["free and unencumbered", "into the public domain", "to the public domain"].iter().any(|m| n.contains(m)));
        found.extend(code.iter().filter(|h| h.single && single).map(|h| h.path.clone()));
        // A file that says at its head that it is a copy of another's, word for word;
        // for one that takes others in, `include!("event.rs")`, those too. Never its folder.
        let by_path: HashMap<&str, &Head> = all_heads.iter().map(|h| (h.path.as_str(), *h)).collect();
        let mut todo: Vec<&str> = all_heads.iter().filter(|h| h.copied).map(|h| h.path.as_str()).collect();
        while let Some(path) = todo.pop() {
            if let Some(head) = by_path.get(path).filter(|_| found.insert(path.to_owned())) {
                todo.extend(head.module.iter().map(String::as_str));
            }
        }
        // A folder whose own first page says it, and which is not most of the project.
        for path in names.iter().filter(|n| readme(n.rsplit('/').next().unwrap_or(n))) {
            let Some(folder) = path.rsplit_once('/').map(|(f, _)| format!("{f}/")) else { continue };
            let part = || names.iter().filter(|n| n.starts_with(&folder)).count() * 2 < names.len();
            if text(path).is_some_and(|t| copied(&t.lines().take(15).collect::<Vec<_>>().join("\n").to_lowercase())) && part() {
                folders.push(folder);
            }
        }
        folders.sort();
        folders.dedup();
        Self { folders, files: found }
    }
}

/// A file whose text says whose the code is: it is asked for by [`Theirs::of`].
#[must_use]
pub fn notice(path: &str) -> bool {
    let own = path.rsplit('/').next().unwrap_or(path);
    let name = own.to_ascii_lowercase();
    licence(own) || name == "composer.json" || readme(own) || !path.contains('/') && (manifest(path) || ["licen", "copying", "readme", "notice", "copyright"].iter().any(|n| name.starts_with(n)))
}

fn readme(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "readme" || name.starts_with("readme.")
}

/// `LICENSE.md`, `LICENSE-MIT`; not `license.test.js`.
fn licence(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let whole = ["license", "licence", "copying"].iter().any(|l| stem.eq_ignore_ascii_case(l)) || ["LICENSE-", "LICENCE-", "COPYING-"].iter().any(|l| stem.starts_with(l));
    whole && !sci_langs::may_read(name)
}

fn manifest(path: &str) -> bool {
    matches!(path.rsplit('/').next().unwrap_or(path), "package.json" | "Cargo.toml" | "pyproject.toml" | "setup.py" | "composer.json" | "go.mod" | "CMakeLists.txt" | "Gemfile")
}

/// What the start of a file of code says.
#[derive(Clone, Debug)]
pub struct Head {
    path: String,
    /// Who holds the rights; `Some` and empty when a licence names nobody.
    holder: Option<Vec<String>>,
    /// It says that it is a library of one file, or the driver of a chip.
    single: bool,
    /// The first of its space of names, in PHP.
    space: Option<String>,
    /// A comment at its head says that it is the code of another, word for word.
    copied: bool,
    /// The files its module takes in, by their path in the project.
    module: Vec<String>,
}

impl Head {
    #[must_use]
    pub fn of(path: &str, source: &str) -> Self {
        let start = source[..source.floor_char_boundary(START)].to_lowercase();
        let start = &start[..start.split_inclusive('\n').take_while(|l| !code(l)).map(str::len).sum()];
        let lines: String = start.lines().take(HEAD).flat_map(|l| [l, "\n"]).collect();
        let single = ["single-header", "single header", "single-file library", "choice of public domain", "mcd application team"].iter().any(|w| lines.contains(w));
        let single = is_c(path) && (single || start[..start.floor_char_boundary(600)].contains("public domain"));
        let space = path.ends_with(".php").then(|| source.lines().take(80).find_map(|l| l.trim_start().strip_prefix("namespace "))).flatten().map(|n| n.trim().trim_end_matches([';', '{', ' ']));
        let copied = copied(&comments(&lines));
        let module = if path.ends_with(".rs") { module_files(path, source) } else { Vec::new() };
        Self {
            path: path.to_owned(),
            holder: signature(start, &lines),
            single,
            space: space.map(|s| s.split('\\').next().unwrap_or(s).to_owned()),
            copied,
            module,
        }
    }
}

/// The lines of a head that are comments.
fn comments(lines: &str) -> String {
    let mut block = false;
    let mut out = String::new();
    for line in lines.lines() {
        let t = line.trim_start();
        if block || t.starts_with("/*") || ["//", "*", "#", "--", "<!--", ";", "%"].iter().any(|m| t.starts_with(m)) {
            out.push_str(t);
            out.push('\n');
        }
        block = match (t.rfind("/*"), t.rfind("*/")) {
            (Some(open), close) if close.is_none_or(|c| c < open) => true,
            (_, Some(_)) => false,
            _ => block,
        };
    }
    out
}

/// "Vendored verbatim from `zellij-utils` 0.44.3". A file that speaks of vendored code, or
/// that a tool must not touch, is not one: what a tool writes is known by `files::generated`.
fn copied(text: &str) -> bool {
    ["vendored verbatim", "vendored from", "vendored copy of", "vendored unmodified", "vendored unchanged", "copied verbatim from", "verbatim copy of"].iter().any(|p| text.contains(p))
}

/// The files a Rust file takes in: `include!("…")` and `mod name;`.
fn module_files(path: &str, source: &str) -> Vec<String> {
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".rs").unwrap_or(file);
    let base = if matches!(stem, "mod" | "lib" | "main") {
        folder.to_owned()
    } else if folder.is_empty() {
        stem.to_owned()
    } else {
        format!("{folder}/{stem}")
    };
    let mut out: Vec<String> = Vec::new();
    for (at, _) in source.match_indices("include!(") {
        let rest = source[at + "include!(".len()..].trim_start();
        if let Some(rest) = rest.strip_prefix('"') {
            if let Some(end) = rest.find('"') {
                out.push(join_path(folder, &rest[..end]));
            }
        }
    }
    let bytes = source.as_bytes();
    for (at, _) in source.match_indices("mod") {
        let before = at.checked_sub(1).and_then(|i| bytes.get(i).copied());
        if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        let after = &source[at + 3..];
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let rest = after.trim_start();
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        if end == 0 || !rest[end..].trim_start().starts_with(';') {
            continue;
        }
        let name = &rest[..end];
        out.push(join_path(&base, &format!("{name}.rs")));
        out.push(join_path(&base, &format!("{name}/mod.rs")));
    }
    out.sort();
    out.dedup();
    out
}

fn join_path(folder: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// The licence of a file stands above its code: below, it may be the text of a test.
fn code(line: &str) -> bool {
    ["import ", "const ", "let ", "var ", "export ", "def "].iter().any(|w| line.starts_with(w)) || line.starts_with("from ") && line.contains(" import ")
}

/// Libraries of one file that say so are of this family; elsewhere the words speak of data.
fn is_c(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| matches!(e.to_ascii_lowercase().as_str(), "c" | "h" | "cc" | "hh" | "cpp" | "hpp" | "cxx" | "hxx" | "inl" | "ipp" | "m" | "mm" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m"))
}

const RIGHTS: [&str; 12] = [
    "permission is hereby granted", "permission to use, copy, modify", "redistribution and use", "licensed under", "license as published", "free software",
    "all rights reserved", "public domain", "license gnu", "@license", "@licence", "spdx-license-identifier",
];

/// Who signs, in the text of a licence at the start of the file or in a line with a year.
fn signature(start: &str, lines: &str) -> Option<Vec<String>> {
    let mut named: Vec<String> = lines.lines().flat_map(holder).collect();
    if named.is_empty() {
        RIGHTS.iter().find(|m| start.contains(**m))?;
        let at = ["copyright", "license gnu", "@author"].iter().find_map(|m| start.find(m))?;
        named = words(start[at..].lines().next().unwrap_or("")).collect();
    }
    named.sort();
    named.dedup();
    Some(named)
}

fn common(w: &str) -> bool {
    w.len() < 3
        || w.starts_with(|c: char| c.is_ascii_digit())
        || matches!(
            w,
            "copyright" | "copyrighttext" | "filecopyrighttext" | "spdx" | "identifier" | "author" | "license" | "licensed" | "under" | "gnu" | "gpl" | "lgpl" | "mit" | "apache" | "bsd" | "rights" | "reserved" | "authors" | "present"
                | "contributors" | "project" | "team" | "software" | "foundation" | "https" | "http" | "github" | "com" | "org" | "net" | "www" | "and" | "the" | "all" | "inc" | "ltd" | "llc" | "gmbh" | "corp" | "corporation"
        )
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).filter(|w| !common(w))
}

/// Who is named by a line such as `// Copyright (c) 2026 Ann Lee`. The text of a licence speaks of a
/// "copyright holder" without a year, and its own author is not that of the code.
fn holder(line: &str) -> Vec<String> {
    let line = line.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '©').to_lowercase();
    if !line.contains("copyright") && !line.starts_with('©') {
        return Vec::new();
    }
    let rest = line.strip_prefix("spdx-filecopyrighttext:").map(str::trim).unwrap_or(&line);
    let rest = rest.strip_prefix("copyright").unwrap_or(rest).trim_start_matches([' ', ':']);
    let rest = rest.strip_prefix("(c)").or_else(|| rest.strip_prefix('©')).unwrap_or(rest).trim_start();
    let dated = rest.starts_with(|c: char| c.is_ascii_digit());
    if dated && !rest.contains("free software foundation") { words(rest).collect() } else { Vec::new() }
}

/// Those of a manifest: `"author": "Ann Lee"`, `authors = [{ name = "Ann Lee" }]`, and its own name.
fn authors(manifest: &str) -> Vec<String> {
    let said = |l: &&str| ["\"author", "authors", "author=", "author =", "\"name\"", "name =", "name="].iter().any(|k| l.trim_start().starts_with(k));
    let mut lines = manifest.lines();
    let mut out = Vec::new();
    while let Some(line) = lines.find(said) {
        out.extend(words(line));
        if line.trim_end().ends_with(['[', '{']) {
            out.extend(lines.by_ref().take(3).flat_map(words));
        }
    }
    out
}

/// Folders under a licence that is not the one of the project, and those where packages were installed, then kept.
fn folders(names: &[String], own: Option<&BTreeSet<String>>, text: &impl Fn(&str) -> Option<String>) -> Vec<String> {
    let known: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut by: HashMap<String, BTreeSet<String>> = HashMap::new();
    for n in names.iter().filter(|n| n.contains('/')) {
        let (folder, name) = n.rsplit_once('/').unwrap_or(("", n));
        let folder = match n.split_once("/LICENSES/") {
            Some((folder, _)) => folder,
            None if licence(name) => folder,
            None => continue,
        };
        let holders: Vec<String> = text(n).iter().flat_map(|t| t.lines()).flat_map(holder).collect();
        // `license.txt` that names nobody: what a tool writes at the start of files.
        if !holders.is_empty() || name.starts_with(char::is_uppercase) {
            by.entry(format!("{folder}/")).or_default().extend(holders);
        }
    }
    let theirs = |(folder, holders): &(String, BTreeSet<String>)| {
        if own.is_some_and(|own| !holders.is_disjoint(own)) {
            return false;
        }
        // A package of the project has a manifest too; one under `lib/` was brought there.
        let brought = folder.split('/').rev().skip(2).any(|d| matches!(d, "lib" | "libs" | "ext" | "submodules"));
        let package = ["package.json", "Cargo.toml", "pyproject.toml", "setup.py", "composer.json", "go.mod", "CMakeLists.txt", "Gemfile"].iter().any(|m| known.contains(format!("{folder}{m}").as_str()));
        brought || !package || own.is_some() && !holders.is_empty()
    };
    // Half of the project is the project.
    let part = |f: &String| names.iter().filter(|n| n.starts_with(f.as_str())).count() * 2 < names.len();
    let mut out: Vec<String> = by.into_iter().filter(theirs).map(|(f, _)| f).filter(part).collect();
    out.extend(installed_beside(names));
    out.sort();
    out.dedup();
    out
}

/// `libs/flask-3.0.dist-info/`, or `ext/` with many packages and none of its
/// own: a folder that Python packages were installed in, then kept.
fn installed_beside(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = names.iter().filter_map(|n| n.split_once(".dist-info/")).filter_map(|(f, _)| f.rsplit_once('/')).map(|(f, _)| format!("{f}/")).collect();
    let mut packages: HashMap<&str, usize> = HashMap::new();
    for folder in names.iter().filter_map(|n| n.strip_suffix("/__init__.py")).filter_map(|f| f.rsplit_once('/')).map(|(up, _)| up) {
        if matches!(folder.rsplit('/').next(), Some("ext" | "lib" | "libs" | "custom_libs" | "external_libs")) {
            *packages.entry(folder).or_default() += 1;
        }
    }
    packages.retain(|folder, count| *count >= 5 && !names.iter().any(|n| n.strip_suffix("/__init__.py") == Some(folder)));
    out.extend(packages.keys().map(|f| format!("{f}/")));
    out
}

/// Files that carry the licence of someone else, in a project whose files
/// carry none: brought there as they are. Where the files are signed, those
/// whose holder signs almost nothing else.
fn signed(code: &[&Head], ours: impl Fn(&[String]) -> bool) -> HashSet<String> {
    let mut by: HashMap<&str, usize> = HashMap::new();
    let all: Vec<(&str, &[String])> = code.iter().filter_map(|h| Some((h.path.as_str(), h.holder.as_deref()?))).collect();
    for word in all.iter().flat_map(|h| h.1) {
        *by.entry(word).or_default() += 1;
    }
    let mut others: Vec<_> = all.iter().filter(|(_, holder)| !holder.is_empty() && !ours(holder)).collect();
    // A project that signs its files signs most of them.
    if all.len() * 5 > code.len() {
        let rare = |holder: &[String]| holder.iter().all(|w| by[w.as_str()] * 20 < all.len());
        others.retain(|(_, holder)| rare(holder));
        // Many people who each sign their part: the project itself.
        if others.len() * 5 >= all.len() {
            others.clear();
        }
    }
    others.into_iter().map(|(path, _)| (*path).to_owned()).collect()
}

/// Files of PHP under a space of names that the project neither declares nor
/// uses for most of what it holds: `enshrined\\svgSanitize`, copied here.
fn spaces(code: &[&Head], composers: &[String]) -> Vec<String> {
    let mut by: HashMap<&str, Vec<&str>> = HashMap::new();
    let count = code.iter().filter(|h| h.path.ends_with(".php")).count();
    for head in code {
        if let Some(space) = &head.space {
            by.entry(space).or_default().push(&head.path);
        }
    }
    let ours = |root: &str| matches!(root, "App" | "Tests" | "Database") || composers.iter().any(|c| c.contains(&format!("\"{root}\\\\")));
    by.into_iter().filter(|(root, paths)| paths.len() * 10 < count && !ours(root)).flat_map(|(_, p)| p).map(str::to_owned).collect()
}

/// A part of a kit of components (shadcn), which its generator wrote here.
#[must_use]
pub fn kit(root: &Path, path: &str) -> bool {
    let above = || path.match_indices('/').map(|(i, _)| root.join(&path[..i]));
    format!("/{path}").contains("/components/ui/") && std::iter::once(root.to_path_buf()).chain(above()).any(|f| f.join("components.json").exists())
}

impl Engine {
    /// What of this project is the code of others; kept while no file changes.
    pub fn theirs(&self, state: &State) -> Theirs {
        let root = self.root();
        let names = files::others(root, |_| true);
        let notices: HashMap<&str, String> = names.iter().filter(|n| notice(n)).filter_map(|n| Some((n.as_str(), files::text(&root.join(n)).ok()?))).collect();
        let mut hash = blake3::Hasher::new();
        for n in &names {
            hash.update(n.as_bytes()).update(&[0]).update(notices.get(n.as_str()).map_or(&[][..], |t| t.as_bytes()));
        }
        for f in &state.files {
            hash.update(&f.key);
        }
        // Without the program, nothing is kept for another one.
        hash.update(&crate::copies::program().unwrap_or_default());
        let key = hash.finalize().as_bytes().to_vec();
        let memory = self.own().join("theirs.bin");
        let kept = store::load(&memory).and_then(|b| postcard::from_bytes(b.strip_prefix(&key[..])?).ok());
        kept.unwrap_or_else(|| {
            let heads = parallel(&state.files, |f| Some(Head::of(&f.path, &files::text(&root.join(&f.path)).ok()?)));
            let found = Theirs::of(&names, &heads, |n| notices.get(n).cloned());
            // Read again next time if it cannot be written.
            let _ = store::save(&memory, &postcard::to_extend(&found, key).expect("plain data"));
            found
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theirs(files: &[(&str, &str)]) -> impl Fn(&str) -> bool {
        let mut files: Vec<(String, String)> = files.iter().map(|(p, t)| ((*p).to_owned(), (*t).to_owned())).collect();
        files.extend((0..40).map(|n| (format!("own/{n}.c"), "int a;\n".into())));
        let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
        let heads: Vec<_> = files.iter().map(|(p, t)| Some(Head::of(p, t))).collect();
        let found = Theirs::of(&names, &heads, |n| files.iter().find(|f| f.0 == n).map(|f| f.1.clone()));
        move |path| found.holds(path)
    }

    #[test]
    fn a_library_copied_whole() {
        let ann = ("LICENSE", "MIT\n\nCopyright © 2025 A.LEE Works\n");
        let json = ("json.hpp", "//  __|  |   JSON for Modern C++\n//\n// SPDX-FileCopyrightText: 2013-2025 Niels Lohmann <https://nlohmann.me>\n// SPDX-License-Identifier: MIT\n");
        let readme = ("README.md", "Uses nlohmann json by Niels Lohmann and amgcl.\n");
        let held = theirs(&[ann, json, readme, ("amgcl/LICENSE.md", "Copyright (c) 2012-2022 Denis Demidov <d@example.org>\n"), ("amgcl/CMakeLists.txt", ""), ("amgcl/a/b.hpp", "int a;"), ("core/LICENSE", "Copyright (c) 2025 A. Lee\n"), ("core/a.c", "int a;"), ("test/license.test.js", "// Copyright (c) 2025\n"), ("test/a.js", "")]);
        assert!(held("json.hpp") && held("amgcl/a/b.hpp") && !held("core/a.c") && !held("test/a.js") && !held("own/1.c"));
    }

    #[test]
    fn what_somebody_else_wrote_is_theirs() {
        let mut files = vec![
            ("libs/shape/COPYING", "Copyright © 2010-2022  Google, Inc.\nCopyright © 2009  Red Hat\n"),
            ("packages/core/LICENSE", "MIT\n\nCopyright (c) 2025 Ann Lee\n"),
            ("packages/core/package.json", "{}"),
            ("gpl/LICENSE", "Copyright (C) 2007 Free Software Foundation, Inc.\nthe copyright holder, prior to 60 days after\ncopyright holder 30 days after\n"),
            ("gpl/package.json", "{}"),
            ("src/a.js", "/*\n * MIT License\n *\n * Copyright (c) 2026 Lovelace Inc.\n */\n"),
            ("src/b.js", "// Copyright 2025-2026 the Ann Lee contributors. All rights reserved.\n"),
            ("src/c.js", "// Copyright holders are told in 3 files\n"),
            ("src/d.c", "/*\nA decoder. Choice of public domain or MIT-0.\n*/"),
            ("LICENSE.md", "Copyright (c) 2026 Ann Lee\n"),
        ];
        let held = theirs(&files);
        assert!(held("libs/shape/src/a.cc") && held("src/a.js") && held("src/d.c") && !held("src/b.js") && !held("src/c.js"));
        assert!(!held("packages/core/a.ts") && !held("gpl/a.c") && !held("a.c"));
        // Who writes the project says so in its manifest.
        files.push(("package.json", "{\n  \"name\": \"shape\",\n  \"author\": {\n    \"name\": \"Lovelace\"\n  }\n}\n"));
        assert!(!theirs(&files)("src/a.js"));
    }

    #[test]
    fn a_kit_is_written_by_its_generator() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/components.json"), "{}").unwrap();
        let kit = |path: &str| super::kit(dir.path(), path);
        assert!(kit("web/src/components/ui/card.tsx") && !kit("web/src/components/card.tsx") && !kit("other/components/ui/card.tsx"));
    }

    #[test]
    fn folders_where_packages_were_installed() {
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|n| (*n).to_owned()).collect() };
        let found = |names: &[String]| folders(names, None, &|_| None);
        assert_eq!(found(&names(&["libs/flask/app.py", "libs/flask-3.0.dist-info/METADATA", "app/lib/a.py", "main.py"])), ["libs/"]);
        let mut many: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|p| format!("ext/{p}/__init__.py")).collect();
        many.extend((0..20).map(|n| format!("app/m{n}.py")));
        assert_eq!(found(&many), ["ext/"]);
        many.push("ext/__init__.py".into());
        assert!(found(&many).is_empty());
    }

    #[test]
    fn a_file_that_another_one_signed() {
        let found = |code: &[(String, &str)]| {
            let heads: Vec<Head> = code.iter().map(|(p, s)| Head::of(p, s)).collect();
            let mut out: Vec<String> = signed(&heads.iter().collect::<Vec<_>>(), |h| h.iter().any(|w| w == "ann")).into_iter().collect();
            out.sort();
            out
        };
        let mut code: Vec<_> = (0..30).map(|n| (format!("src/{n}.c"), "/* Copyright 2020 Ann Lee. Licensed under the MIT license. */\n")).collect();
        code.push(("src/tpl.c".into(), "/* Copyright (c) 2005 Troy Hanson\n * Redistribution and use in source */\n"));
        assert_eq!(found(&code), ["src/tpl.c"]);
        // A short name signs as well as another, and a line without a name says nothing.
        let short: Vec<_> = (0..30).map(|n| (format!("src/{n}.c"), if n % 2 == 0 { "/* Copyright 2009 Vic Lee, free software */\n" } else { "/* Copyright (C) 2009, free software */\n" })).collect();
        assert!(found(&short).is_empty());
    }

    #[test]
    fn a_licence_that_is_not_of_the_file() {
        let said = |path: &str, text: &str| Head::of(path, text);
        let quoted = said("tests/a.js", "import a from 'a';\nconst LICENSE = `\n * Copyright 2020 Troy Hanson, free software\n`;\n");
        assert!(quoted.holder.is_none() && !said("src/world.ts", "/* From Natural Earth (public domain). */\n").single && said("src/w.h", "/* Public domain. */\n").single);
        // The notice of the project says who it is, and a text to put at the start of files is no licence.
        let held = theirs(&[("LICENSE", "GNU GENERAL PUBLIC LICENSE\n"), ("NOTICE", "Shop\nCopyright 2025 Nuvo Inc\n\nHolds pdf\nCopyright 2011 Mozilla\n"), ("main/a.c", "// Copyright 2025 Nuvo Inc\n// free software\n"), ("web/pdf.c", "// Copyright 2011 Mozilla\n// free software\n"), ("tests/license.txt", "This is free software\n"), ("tests/b.c", "int b;\n")]);
        assert!(!held("main/a.c") && held("web/pdf.c") && !held("tests/b.c"));
    }

    #[test]
    fn only_what_says_it_is_a_copy_is_one() {
        let held = theirs(&[
            ("proto/README.md", "Vendored verbatim from upstream.\n"),
            ("proto/a.rs", "pub fn lost() {}\n"),
            ("copied/b.rs", "// Vendored from upstream 1.2, do not edit.\nfn kept() {}\n"),
            ("copied/c.rs", "fn sibling() {}\n"),
            ("wire/mod.rs", "//! Vendored verbatim from `wire` 0.4 (MIT).\ninclude!(\"event.rs\");\n"),
            ("wire/event.rs", "pub fn event() {}\n"),
            ("lib/table.js", "// Generated by tables.py. Do not edit.\nconst a = 1\n"),
            ("lib/own.js", "// Reads the files generated by the vendored parser.\nconst b = 1\n"),
            ("lib/README.md", "Our helpers. The vendored ones are in proto.\n"),
            ("src/main.rs", "fn main() {}\n"),
            ("src/own.rs", "fn own() { let s = \"vendored verbatim\"; }\n"),
        ]);
        assert!(held("proto/a.rs") && held("copied/b.rs") && held("wire/mod.rs") && held("wire/event.rs"));
        for ours in ["copied/c.rs", "lib/own.js", "lib/table.js", "src/main.rs", "src/own.rs"] {
            assert!(!held(ours), "{ours}");
        }
    }

    #[test]
    fn a_space_of_names_that_someone_else_owns() {
        let mut code: Vec<_> = (0..30).map(|n| Head::of(&format!("src/A{n}.php"), "<?php\nnamespace Shop\\Cart;\n")).collect();
        code.push(Head::of("lib/Clean.php", "<?php\nnamespace enshrined\\svg;\n"));
        code.push(Head::of("tools/Own.php", "<?php\nnamespace Tools;\n"));
        let composer = r#"{"autoload": {"psr-4": {"Shop\\": "src/", "Tools\\": "tools/"}}}"#;
        assert_eq!(spaces(&code.iter().collect::<Vec<_>>(), &[composer.to_owned()]), ["lib/Clean.php"]);
    }
}
