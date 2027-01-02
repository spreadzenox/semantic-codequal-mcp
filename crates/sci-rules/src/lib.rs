//! Knowledge a project holds several times: tables of constants, regular
//! expressions, queries, addresses, settings read again and again, and the
//! same condition written twice. Copied statements are the matter of
//! `sci-dup`; here two places may share no line and still have to change
//! together, even written in two languages.
pub mod data;
mod facts;
mod notes;
pub mod lines;
pub mod measure;
pub mod near;
mod plain;
mod project;
mod read;
mod say;
mod sql;
pub mod values;
mod weight;

mod find {
    pub mod constants;
    pub mod queries;
    pub mod resources;
    pub mod rules;
    pub mod tables;
}

/// Longer files are data or were written by a tool.
pub const LONGEST: usize = 1_000_000;
/// The same for files of data: people write shorter ones.
pub const LONGEST_DATA: usize = 200_000;

pub use facts::{Facts, Lines};
pub use project::{File, Finding, Place, What};

/// Whether a path is worth opening, and what [`facts`] will make of it.
pub fn reads(path: &str) -> bool {
    reads_data(path) || data::format(path).is_none() && sci_langs::may_read(path)
}

/// The files of data worth opening, and those that say where a program starts.
pub fn reads_data(path: &str) -> bool {
    project::starts(path) && !sci_langs::may_read(path) || data::format(path).is_some() && !project::aside(path)
}

/// What one file holds; `None` when it is not in a language read here.
pub fn facts(path: &str, source: &str) -> Option<Facts> {
    let (project, deps) = manifest(path, source);
    let held = |mut facts: Facts| {
        facts.project = project.clone();
        facts.deps = deps.clone();
        facts
    };
    match data::format(path) {
        None if reads_data(path) => Some(held(Facts::default())),
        Some(_) if source.len() > LONGEST_DATA => None,
        Some(format) => Some(held(kept(path, source, data::facts(format, source)))),
        None => {
            let source = &*sci_langs::code(path, source);
            Some(held(of(path, &sci_langs::read(path, source)?, source)))
        }
    }
}

/// A value in quotes, as a manifest writes it: `"x"` or `'x'`.
fn quoted(text: &str) -> Option<String> {
    let text = text.trim();
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text[quote.len_utf8()..].split(quote).next().map(str::to_owned)
}

/// The name of a program and what it depends on, from the manifests that no
/// adapter reads: Cargo, npm and Go in the lines they are usually written,
/// and pyproject. Read by eye: a strange spelling gives less.
fn manifest(path: &str, source: &str) -> (Vec<String>, Vec<String>) {
    let file = path.rsplit('/').next().unwrap_or("");
    let (mut names, mut deps) = (Vec::new(), Vec::new());
    match file {
        "Cargo.toml" => {
            let mut section = String::new();
            for line in source.lines() {
                let line = line.split('#').next().unwrap_or("").trim();
                if line.starts_with('[') {
                    section = line.trim_matches(['[', ']']).trim().to_owned();
                    if let Some(dep) = section.strip_prefix("dependencies.").or_else(|| section.strip_prefix("dev-dependencies.")) {
                        deps.push(dep.split('.').next().unwrap_or(dep).trim().trim_matches('"').to_owned());
                    }
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else { continue };
                let key = key.trim();
                if section == "package" && key == "name" {
                    if let Some(name) = quoted(value) {
                        names.push(name);
                    }
                } else if section == "dependencies" || section == "dev-dependencies" || section.ends_with(".dependencies") || section.ends_with(".dev-dependencies") {
                    deps.push(key.trim().trim_matches('"').to_owned());
                }
            }
        }
        "package.json" => {
            if let Some(at) = source.find("\"name\"") {
                if let Some(name) = source[at + 6..].trim_start().strip_prefix(':').and_then(quoted) {
                    names.push(name);
                }
            }
            if let Some(at) = source.find("\"dependencies\"") {
                let rest = &source[at..];
                if let Some(open) = rest.find('{') {
                    let (mut depth, mut word, mut chars) = (0i32, String::new(), rest[open..].chars().peekable());
                    let mut inside = false;
                    while let Some(c) = chars.next() {
                        if inside {
                            if c == '"' {
                                inside = false;
                                let mut next = chars.clone();
                                if next.by_ref().find(|n| !n.is_whitespace()) == Some(':') && depth == 1 {
                                    deps.push(std::mem::take(&mut word));
                                }
                            } else {
                                word.push(c);
                            }
                            continue;
                        }
                        match c {
                            '"' => {
                                inside = true;
                                word.clear();
                            }
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        "pyproject.toml" => {
            let (mut section, mut in_deps) = (String::new(), false);
            for line in source.lines() {
                let text = line.split('#').next().unwrap_or("").trim();
                if in_deps {
                    for part in text.split('"').skip(1).step_by(2) {
                        let name: String = part.chars().take_while(|c| !matches!(c, '<' | '>' | '=' | '!' | '~' | ';' | ' ' | '\t' | '[')).collect();
                        if !name.is_empty() {
                            deps.push(name);
                        }
                    }
                    if text.contains(']') {
                        in_deps = false;
                    }
                    continue;
                }
                if text.starts_with('[') {
                    section = text.trim_matches(['[', ']']).trim().to_owned();
                    continue;
                }
                let Some((key, value)) = text.split_once('=') else { continue };
                if section == "project" && key.trim() == "name" {
                    if let Some(name) = quoted(value) {
                        names.push(name);
                    }
                } else if section == "project" && key.trim() == "dependencies" && value.contains('[') {
                    in_deps = !value.contains(']');
                    for part in value.split('"').skip(1).step_by(2) {
                        let name: String = part.chars().take_while(|c| !matches!(c, '<' | '>' | '=' | '!' | '~' | ';' | ' ' | '\t' | '[')).collect();
                        if !name.is_empty() {
                            deps.push(name);
                        }
                    }
                }
            }
        }
        "go.mod" => {
            let mut block = false;
            for line in source.lines() {
                let text = line.split("//").next().unwrap_or("").trim();
                if text == "require (" {
                    block = true;
                    continue;
                }
                if block && text == ")" {
                    block = false;
                    continue;
                }
                let mut words = text.split_whitespace();
                match words.next() {
                    Some("module") => {
                        if let Some(module) = words.next() {
                            names.push(module.to_owned());
                            if let Some(last) = module.rsplit('/').next().filter(|l| *l != module) {
                                names.push(last.to_owned());
                            }
                        }
                    }
                    Some("require") => {
                        if let Some(dep) = words.next() {
                            deps.push(dep.to_owned());
                        }
                    }
                    Some(dep) if block => deps.push(dep.to_owned()),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    (names, deps)
}

/// The same for a file of code whose tree is there.
pub fn of(path: &str, tree: &sci_uast::Tree, source: &str) -> Facts {
    if data::format(path).is_some() || source.len() > LONGEST {
        return Facts::default();
    }
    kept(path, source, Facts { lang: Some(tree.lang).filter(|_| sci_langs::unsure(path)), ..read::facts(tree, source) })
}

fn kept(path: &str, source: &str, mut facts: Facts) -> Facts {
    facts.lines = source.lines().count() as u32;
    if project::aside(path) {
        return facts.heard();
    }
    facts.notes = notes::notes(source);
    facts
}

/// What several places hold together, the surest first.
pub fn find(files: &[File]) -> Vec<Finding> {
    let project = project::Project::new(files);
    let finders: [fn(&project::Project) -> Vec<project::Found>; 5] = [find::tables::find, find::constants::find, find::queries::find, find::resources::find, find::rules::find];
    // Side by side, their answers in the order of the list.
    let out = std::thread::scope(|scope| {
        let runs = finders.map(|find| scope.spawn({
            let project = &project;
            move || find(project)
        }));
        runs.into_iter().flat_map(|run| run.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    project::settle(&project, out)
}

/// `f` of each item, on every CPU, in order.
fn parallel<T: Send, U: Send>(items: Vec<T>, f: impl Fn(T) -> U + Sync) -> Vec<U> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Neighbours cost alike: each thread takes one item of every few.
    let mut parts: Vec<Vec<T>> = (0..threads).map(|_| Vec::new()).collect();
    items.into_iter().enumerate().for_each(|(n, item)| parts[n % threads].push(item));
    let done: Vec<Vec<U>> = std::thread::scope(|scope| {
        let runs: Vec<_> = parts.into_iter().map(|part| scope.spawn(|| part.into_iter().map(&f).collect())).collect();
        runs.into_iter().map(|run| run.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    let mut done: Vec<_> = done.into_iter().map(Vec::into_iter).collect();
    (0..).map_while(|n| done[n % threads].next()).collect()
}
