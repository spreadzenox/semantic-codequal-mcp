//! Files that a published package of npm gives to who installs it. Without `exports` in its
//! package.json, `require('cart/lib/total')` opens any of them: what they offer may be in use elsewhere.
use crate::{packages::{self, Sources}, text};

#[derive(Debug, Default)]
pub struct Shipped {
    sure: Vec<Package>,
    /// Folders of the other packages, and whether each may be published all the same: an entry
    /// for the code of others, and nothing that says that it stays here.
    others: Vec<(String, bool)>,
}

#[derive(Debug)]
struct Package {
    folder: String,
    /// What `files` names, in its order; nothing: all of it.
    given: Option<Vec<String>>,
    /// What `.npmignore` leaves out.
    left: Vec<String>,
}

impl Shipped {
    pub fn of(sources: &Sources<'_>) -> Self {
        let readme = sources.texts.iter().find(|(p, _)| p.eq_ignore_ascii_case("readme.md")).map_or("", |(_, t)| t);
        let publishes = sources.texts.iter().any(|(p, t)| (p.contains(".github/workflows/") || p.ends_with(".gitlab-ci.yml")) && ["npm publish", "yarn publish", "bun publish", "changeset publish"].iter().any(|w| t.contains(w)));
        let mut others = Vec::new();
        let mut sure: Vec<Package> = sources.texts.iter().filter(|(p, _)| text::file_name(p) == "package.json" && !text::is_test(p)).filter_map(|(path, written)| {
            let value: serde_json::Value = serde_json::from_str(written.trim_start_matches('\u{feff}')).ok()?;
            let (folder, private) = (text::folder(path).to_owned(), value["private"].as_bool() == Some(true));
            let Some(name) = value["name"].as_str() else {
                others.extend(private.then_some((folder, false)));
                return None;
            };
            // An editor takes an extension by its entry alone; Unity, a package by its C#.
            if private || value["version"].is_null() || !value["exports"].is_null() || value["engines"]["vscode"].is_string() || value["unity"].is_string() || packages::program(&value) {
                others.push((folder, false));
                return None;
            }
            let ignored = if folder.is_empty() { ".npmignore".to_owned() } else { format!("{folder}/.npmignore") };
            let ignored = sources.texts.get(&ignored);
            let given = value["files"].as_array().map(|f| f.iter().filter_map(|p| p.as_str().map(str::to_owned)).collect());
            // `npm init` gives a name and a version to every application: something else has to say that it goes out.
            let goes = given.is_some() || ignored.is_some() || asked_for(readme, name) || publishes && folder.is_empty();
            if !goes {
                let beside = |name: &str| sources.paths.binary_search(&if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }).is_ok();
                let entry = ["main", "module", "types", "typings"].iter().any(|k| !value[*k].is_null());
                // Obsidian takes the built entry of an extension, as an editor does.
                let guest = ["dependencies", "devDependencies"].iter().any(|k| !value[*k]["obsidian"].is_null());
                let may = entry && !guest && !packages::packed(&value, &beside) && !packages::shows(&folder);
                others.push((folder, may));
                return None;
            }
            Some(Package { folder, given, left: ignored.map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect()).unwrap_or_default() })
        }).collect();
        sure.sort_by(|a, b| a.folder.cmp(&b.folder));
        Self { sure, others }
    }

    pub fn holds(&self, path: &str) -> bool {
        self.sure.iter().any(|p| {
            within(&p.folder, path).is_some_and(|rest| match &p.given {
                Some(given) => last(given, rest, false),
                None => !last(&p.left, rest, true),
            })
        })
    }

    /// Nothing says that its package is published, nor that it is not. The nearest package decides.
    pub fn may_hold(&self, path: &str) -> bool {
        let sure = self.sure.iter().map(|p| (p.folder.as_str(), false));
        let near = self.others.iter().map(|(f, may)| (f.as_str(), *may)).chain(sure).filter(|(f, _)| within(f, path).is_some());
        near.max_by_key(|(f, _)| f.len()).is_some_and(|(_, may)| may)
    }
}

/// The path from this folder, when it is under it.
fn within<'p>(folder: &str, path: &'p str) -> Option<&'p str> {
    if folder.is_empty() { Some(path) } else { path.strip_prefix(folder)?.strip_prefix('/') }
}

/// `npm install cart`, not `npm install -g cart`, which takes a program.
fn asked_for(readme: &str, name: &str) -> bool {
    ["npm install ", "npm i ", "yarn add ", "pnpm add ", "bun add "].iter().any(|c| readme.match_indices(c).any(|(at, _)| readme[at + c.len()..].lines().next().is_some_and(|l| !l.contains("-g") && l.split(|c: char| c.is_whitespace() || c == '`').any(|w| w == name))))
}

/// The last line that speaks of this file decides, `!` takes it back. `free`: a name alone is looked for in every folder.
fn last(lines: &[String], path: &str, free: bool) -> bool {
    lines.iter().rev().find_map(|line| {
        let (says, line) = line.strip_prefix('!').map_or((true, line.as_str()), |rest| (false, rest));
        let line = line.trim_start_matches("./").trim_end_matches('/');
        let line = ["/**/*", "/**", "/*"].iter().find_map(|e| line.strip_suffix(e)).unwrap_or(line);
        let (line, free) = (line.trim_start_matches('/'), free && !line.contains('/'));
        let parts: Vec<&str> = path.split('/').collect();
        let wanted: Vec<&str> = line.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
        let starts = if free { 0..parts.len() } else { 0..1 };
        (wanted.is_empty() || starts.into_iter().any(|from| fits(&wanted, &parts[from..]))).then_some(says)
    }).unwrap_or(false)
}

/// These folders lead to the file, or to a folder that holds it.
fn fits(wanted: &[&str], parts: &[&str]) -> bool {
    match (wanted.split_first(), parts.split_first()) {
        (None, _) => true,
        (Some((&"**", rest)), _) => (0..=parts.len()).any(|n| fits(rest, &parts[n..])),
        (Some((one, rest)), Some((part, more))) => star(one, part) && fits(rest, more),
        (Some(_), None) => false,
    }
}

fn star(wanted: &str, part: &str) -> bool {
    match wanted.split_once('*') {
        None => wanted == part,
        Some((start, rest)) => part.strip_prefix(start).is_some_and(|p| p.char_indices().map(|c| c.0).chain([p.len()]).any(|at| star(rest, &p[at..]))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(files: &[(&str, &str)]) -> Shipped {
        let mut paths: Vec<String> = files.iter().map(|f| f.0.to_owned()).collect();
        paths.sort();
        let texts = files.iter().map(|f| (f.0.to_owned(), f.1.to_owned())).collect();
        Shipped::of(&Sources { paths: &paths, texts: &texts })
    }

    fn shipped(files: &[(&str, &str)], path: &str) -> bool {
        of(files).holds(path)
    }

    #[test]
    fn what_may_go_out() {
        let may = |more: &str| of(&[("package.json", &format!("{{\"name\":\"cart\",\"version\":\"1.0.0\"{more}}}"))]).may_hold("lib/a.js");
        assert!(may(",\"main\":\"index.js\"") && may(",\"main\":\"index.js\",\"bin\":\"cli.js\""));
        // It says that it stays here, has no entry, is an application of a desk, or is told as published.
        let not = ["", ",\"main\":\"a.js\",\"private\":true", ",\"bin\":\"cli.js\"", ",\"main\":\"a.js\",\"exports\":\"./a.js\"", ",\"main\":\"a.js\",\"devDependencies\":{\"electron\":\"1\"}", ",\"main\":\"a.js\",\"devDependencies\":{\"obsidian\":\"1\"}", ",\"main\":\"a.js\",\"files\":[\"lib\"]"];
        assert_eq!(not.map(may), [false; 7]);
        // The nearest package decides.
        let two = of(&[("package.json", "{\"name\":\"a\",\"version\":\"1.0.0\",\"main\":\"a.js\"}"), ("web/package.json", "{\"private\":true}"), ("examples/package.json", "{\"name\":\"c\",\"version\":\"1.0.0\",\"main\":\"a.js\"}")]);
        assert_eq!(["lib/a.js", "web/a.js", "website/a.js", "examples/a.js"].map(|p| two.may_hold(p)), [true, false, true, false]);
    }

    #[test]
    fn what_a_package_gives() {
        let with = |more: &str, path: &str| shipped(&[("package.json", &format!("{{\"name\":\"cart\",\"version\":\"1.0.0\"{more}}}"))], path);
        let files = ",\"files\":[\"index.js\",\"lib/\",\"src/**/*\",\"!src/**/*.test.js\",\"bin/*.mjs\"]";
        assert_eq!(["index.js", "lib/a/b.js", "src/a.js", "src/a/b.test.js", "bin/a.mjs", "bin/a.js", "other/a.js"].map(|p| with(files, p)), [true, true, true, false, true, false, false]);
        assert!(with(",\"files\":[\".\"]", "a/b.js") && with(",\"files\":[\"**/*\"]", "a/b.js"));
        // An application, a private package, one that says what it opens.
        assert!(!with("", "lib/a.js") && !with(&format!("{files},\"private\":true"), "lib/a.js") && !with(&format!("{files},\"exports\":\"./index.js\""), "lib/a.js"));
        // A program and nothing else.
        assert!(!with(",\"bin\":\"cli.js\"", "lib/a.js") && !with(&format!("{files},\"bin\":\"cli.js\""), "lib/a.js"));
        assert!(["main", "module", "types"].iter().all(|k| with(&format!("{files},\"bin\":\"cli.js\",\"{k}\":\"index.js\""), "lib/a.js")));
    }

    #[test]
    fn what_says_that_it_goes_out() {
        let one = ("package.json", "{\"name\":\"@shop/cart\",\"version\":\"1.0.0\",\"main\":\"index.js\"}");
        assert!(shipped(&[one, ("README.md", "```sh\nnpm install @shop/cart\n```\n")], "lib/a.js"));
        assert!(!shipped(&[one, ("README.md", "npm install -g @shop/cart\nnpm install\n")], "lib/a.js"));
        assert!(shipped(&[one, (".github/workflows/out.yml", "- run: npm publish\n")], "lib/a.js"));
        let left = (".npmignore", "# ours\nscripts/\n*.draft.js\n");
        assert_eq!(["lib/a.js", "scripts/a.js", "lib/scripts/a.js", "lib/a.draft.js"].map(|p| shipped(&[one, left], p)), [true, false, false, false]);
    }
}
