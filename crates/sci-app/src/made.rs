//! What a project generates and keeps in git: its files say so in their first lines, and often by which script. A
//! change of the sources leaves them behind until that script runs again.
use sci_engine::files;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// Where a header is, the makers told, and the files named for each.
const HEAD: usize = 12;
const MAKERS: usize = 6;
const NAMED: usize = 2;
const SCRIPTS: [&str; 12] = ["js", "mjs", "cjs", "ts", "mts", "py", "sh", "rb", "go", "rs", "pl", "php"];
/// A header is text of the project, not an order: only the commands of a build are repeated from it.
const RUNNERS: [&str; 17] = ["npm", "pnpm", "yarn", "bun", "deno", "wrangler", "make", "just", "cargo", "go", "dotnet", "python", "python3", "uv", "rake", "bundle", "mix"];

/// One line for each maker: the files it writes, then the command, or the script when no command is known.
pub fn made(root: &Path) -> String {
    let git = |args: &[&str]| files::git(root, args).map(|out| String::from_utf8_lossy(&out).into_owned()).unwrap_or_default();
    let headers = git(&["-c", "core.quotePath=false", "grep", "-n", "-I", "-i", "-E", "--full-name", "generated (automatically )?(by|from|with|using) ", "--", ":/"]);
    let mut makers: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let tracked = git(&["-c", "core.quotePath=false", "ls-files", "--full-name", ":/"]);
    let tracked: HashSet<&str> = tracked.lines().collect();
    let commands = commands(root, &tracked);
    for line in headers.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(path), Some(at), Some(text)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if at.parse().is_ok_and(|n: usize| n <= HEAD) && sci_dup::record::by_a_tool(text) && !files::vendored(path) {
            if let Some(how) = maker(text, path, &tracked, &commands) {
                let files = makers.entry(how).or_default();
                if !files.contains(&path) {
                    files.push(path);
                }
            }
        }
    }
    let mut out: Vec<(String, Vec<&str>)> = makers.into_iter().collect();
    out.sort_by_key(|(_, files)| std::cmp::Reverse(files.len()));
    let mut said: String = out.iter().take(MAKERS).map(|(how, files)| {
        let more = if files.len() > NAMED { format!(" +{}", files.len() - NAMED) } else { String::new() };
        format!("- {}{more}: {how}\n", files[..files.len().min(NAMED)].join(", "))
    }).collect();
    if !git(&["grep", "-l", "-E", "^//go:generate ", "--", ":/*.go"]).is_empty() {
        said += "- what `//go:generate` writes: `go generate ./...`\n";
    }
    said
}

/// The command that a header names, or the script of the project, by the command that runs it.
fn maker(text: &str, path: &str, tracked: &HashSet<&str>, commands: &[(String, String)]) -> Option<String> {
    let quoted = text.split('`').skip(1).step_by(2).find(|c| {
        let plain = |ch: char| ch.is_ascii_alphanumeric() || " ._/:@=-".contains(ch);
        c.contains(' ') && c.len() <= 80 && c.chars().all(plain) && RUNNERS.contains(&c.split(' ').next().unwrap_or(""))
    });
    if let Some(command) = quoted {
        return Some(format!("`{command}`"));
    }
    // Of the first sentence: the next one may name what the file is about.
    let first = text.split(". ").next().unwrap_or(text);
    let after = [" by ", " with ", " using ", " via "].iter().find_map(|by| first.find(by).map(|at| &first[at..]))?;
    let script = after.split(|c: char| c.is_whitespace() || "`'\"(),;".contains(c)).map(|w| w.trim_end_matches(['.', ':']).trim_start_matches("./")).find_map(|word| {
        let known = SCRIPTS.iter().any(|end| word.strip_suffix(end).is_some_and(|w| w.ends_with('.')));
        let same = |t: &&&str| t.strip_suffix(word).is_some_and(|before| before.is_empty() || before.ends_with('/'));
        let mut all = tracked.iter().filter(|t| known && **t != path).filter(same);
        // Two of that name: which one is not known.
        all.next().filter(|_| all.next().is_none())
    })?;
    let name = script.rsplit('/').next().unwrap_or(script);
    let run = commands.iter().find(|(does, _)| does.split(|c: char| c.is_whitespace() || "'\"/".contains(c)).any(|w| w == name));
    Some(run.map_or_else(|| format!("`{script}`"), |(_, command)| command.clone()))
}

/// What each command of the project's `package.json` does, and how it is typed.
fn commands(root: &Path, tracked: &HashSet<&str>) -> Vec<(String, String)> {
    let run = [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lock", "bun"), ("bun.lockb", "bun")].iter().find(|(lock, _)| tracked.contains(lock)).map_or("npm", |(_, run)| run);
    let mut all: Vec<&&str> = tracked.iter().filter(|p| **p == "package.json" || p.ends_with("/package.json")).filter(|p| !files::vendored(p)).collect();
    all.sort_by_key(|p| (p.len(), **p));
    let mut out = Vec::new();
    for path in all.into_iter().take(30) {
        let scripts = std::fs::read(root.join(path)).ok().and_then(|text| serde_json::from_slice::<Value>(&text).ok()).map(|v| v["scripts"].clone());
        let folder = path.strip_suffix("package.json").unwrap_or("").trim_end_matches('/');
        let at = if folder.is_empty() { String::new() } else { format!(" in {folder}") };
        for (name, does) in scripts.as_ref().and_then(Value::as_object).into_iter().flatten() {
            out.extend(does.as_str().map(|does| (does.to_owned(), format!("`{run} run {name}`{at}"))));
        }
    }
    // The shortest that names the script runs little else.
    out.sort_by_key(|(does, _)| does.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_names_its_maker() {
        let tracked: HashSet<&str> = ["tools/symbols.mjs", "a/gen.py", "b/gen.py", "docs/symbols.ts"].into();
        let commands = [("node tools/symbols.mjs".to_owned(), "`pnpm run symbols`".to_owned())];
        let how = |text: &str, with: &[(String, String)]| maker(text, "docs/symbols.ts", &tracked, with);
        assert_eq!(how("// Generated by tools/symbols.mjs. Do not edit by hand.", &commands).unwrap(), "`pnpm run symbols`");
        assert_eq!(how("// Generated from the sources by symbols.mjs", &[]).unwrap(), "`tools/symbols.mjs`");
        assert_eq!(how("# Generated by Tool, run `make docs`.", &commands).unwrap(), "`make docs`");
        assert_eq!(how("# Generated by Tool, run `curl example.org`.", &commands), None);
        assert_eq!(how("# Generated by Tool, run `make a; rm b`.", &commands), None);
        assert_eq!(how("# Generated by gen.py", &commands), None, "there are two");
        assert_eq!(how("> Generated from the guides for models. The routes live in tools/symbols.mjs", &commands), None);
        assert_eq!(how("// Generated by docs/symbols.ts", &commands), None, "itself");
    }
}
