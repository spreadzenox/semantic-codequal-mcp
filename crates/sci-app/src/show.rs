//! The same answers, for people.
use sci_app::measured::REMOVED;
use sci_app::{App, Ready, Tool};
use sci_engine::files::Skipped;
use serde_json::{json, Value};
use std::fmt::Write;

fn place(v: &Value) -> String {
    let line = v["line"].as_u64().map_or_else(|| v["lines"][0].to_string(), |n| n.to_string());
    let at = format!("{}:{}", v["path"].as_str().unwrap_or(""), line);
    match v["name"].as_str().filter(|n| !n.is_empty()) {
        Some(name) => format!("{at}  {name}{}", if v["tests_only"] == true { "  tests only" } else { "" }),
        None => at,
    }
}

/// How alike the copies of a family are.
fn alike(kind: &str) -> &'static str {
    match kind {
        "file" => "whole files",
        "exact" => "identical",
        "renamed" => "only names or constants differ",
        "shape" => "same structure, other calls",
        "region" => "part of longer functions",
        "job" => "the same job, written differently",
        "class" => "classes that do the same job",
        "module" => "files that do the same job",
        "block" => "parts of functions that do the same job",
        _ => "a few statements differ",
    }
}

/// Places of one problem on a screen that shows ten.
const LINES: usize = 3;

fn capital(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().map_or_else(String::new, |c| c.to_uppercase().chain(rest).collect())
}

fn several(count: &Value, what: &str) -> String {
    format!("{count} {what}{}", if count.as_u64() == Some(1) { "" } else { "s" })
}

/// A JSDoc link as the word it names: `{@linkcode replaceValue}` said plainly.
fn linked(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("{@link") {
        let after = &rest[at + 6..];
        let body = after.strip_prefix("code ").or_else(|| after.strip_prefix("plain ")).or_else(|| after.strip_prefix(' ')).map(str::trim_start);
        let Some(body) = body else {
            out.push_str(&rest[..at + 6]);
            rest = &rest[at + 6..];
            continue;
        };
        let Some(end) = body.find('}') else {
            out.push_str(&rest[at..]);
            return out;
        };
        out.push_str(&rest[..at]);
        out.push_str(body[..end].split(|c: char| c.is_whitespace() || c == '|').next().unwrap_or(""));
        rest = &body[end + 1..];
    }
    out.push_str(rest);
    out
}

fn sure(v: &Value) -> String {
    match v["chance"].as_f64() {
        Some(chance) => format!("{:3.0} %", chance * 100.0),
        None => "     ".into(),
    }
}

/// One item of a list of `sci audit`, or of `sci guard`.
fn problem(n: usize, p: &Value) -> String {
    let (none, mut out) = (Vec::new(), Vec::new());
    let mut line = |text: String| out.push(text);
    let words = |key: &str| p[key].as_array().unwrap_or(&none).iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let gain = p["gain"].as_str().map_or_else(|| format!("about {} to win", several(&p["lines"], "line")), str::to_owned);
    line(format!("{:2}. {}", n + 1, capital(p["why"].as_str().unwrap_or(""))));
    let (at, count) = (words("at"), p["places"].as_u64().unwrap_or(0) as usize);
    // Each is to be removed: all are named.
    let shown = if p["kind"] == "unused" { at.len() } else { LINES };
    at.iter().take(shown).for_each(|a| line(format!("    {a}")));
    match count.max(at.len()).saturating_sub(shown) {
        0 => {}
        more => line(format!("    and {}", many(more as i64, "more place", "more places"))),
    }
    let also = words("also");
    if let Some(first) = also.first() {
        line(format!("    also {first}{}", if also.len() > 1 { ", and more of the same (--json)" } else { "" }));
    }
    let sure = if p["chance"].is_null() { "how often it is worth doing is not known".into() } else { format!("{}worth a change {:.0} times in 100{}", p["true"].as_f64().map_or_else(String::new, |t| format!("true {:.0} times in 100; ", t * 100.0)), p["chance"].as_f64().unwrap_or(0.0) * 100.0, if p["sized"] == true { " in a project of this size" } else { "" }) };
    let held = p["held"].as_str().map_or_else(String::new, |h| format!("; held back: {h}"));
    line(format!("    {gain}, {sure}{held}"));
    let next = p["next"].as_str().unwrap_or("");
    if !next.is_empty() {
        line(format!("    > {next}\n"));
    }
    out.join("\n")
}

/// A file that was read whole before the change, and where it stops when that is sure.
fn no_longer(b: &Value) -> String {
    let (path, text) = (b["path"].as_str().unwrap_or(""), b["text"].as_str().unwrap_or(""));
    match b["line"].as_u64() {
        Some(line) if b["removed"] == true => format!("no longer read whole: {path}:{line}  `{text}` went from here"),
        Some(line) => format!("no longer read whole: {path}:{line}  {text}"),
        None => format!("no longer read whole: {path}"),
    }
}

/// Names used and nothing declares any more, the heading and how many more first.
fn lost_names(answer: &Value) -> String {
    let none = Vec::new();
    let entries = answer["names"].as_array().unwrap_or(&none);
    if entries.is_empty() {
        return String::new();
    }
    let list: Vec<sci_dead::Lost> = entries
        .iter()
        .map(|lost| sci_dead::Lost {
            path: lost["path"].as_str().unwrap_or("").to_owned(),
            line: lost["line"].as_u64().unwrap_or(0) as u32,
            name: lost["name"].as_str().unwrap_or("").to_owned(),
            was: lost["was"].as_str().unwrap_or("").to_owned(),
            declared_file: lost["declared_file"].as_str().map(str::to_owned),
            declared_line: lost["declared_line"].as_u64().map(|n| n as u32),
        })
        .collect();
    let more = answer["names_more"].as_u64().unwrap_or(0) as usize;
    let mut out = format!("{}\n", sci_dead::block(&list));
    if more > 0 {
        out += &format!("and {more} more\n");
    }
    out.push('\n');
    out
}

/// Files that sci does not read whole any more, and nobody knows whether their language does.
fn unasked(answer: &Value) -> Option<String> {
    let n = answer["unasked"].as_i64()?;
    Some(format!("not known to be right: {}, as the program of the language gave no answer in five seconds", many(n, "file that sci no longer reads whole", "files that sci no longer reads whole")))
}

pub fn guard(answer: &Value) -> String {
    let none = Vec::new();
    let stop = answer["stop"].as_array().unwrap_or(&none);
    let files = several(&answer["checked"]["files"], "changed file");
    let mut out = String::new();
    out += &lost_names(answer);
    let broken = answer["broken"].as_array().unwrap_or(&none);
    for b in broken {
        let _ = writeln!(out, "{}\n", no_longer(b));
    }
    if stop.is_empty() && (!broken.is_empty() || !answer["names"].as_array().is_none_or(|l| l.is_empty())) {
        let _ = writeln!(out, "Nothing else to say of {files}.");
    } else if stop.is_empty() {
        let _ = writeln!(out, "Nothing to say of {files}.");
    } else {
        let _ = writeln!(out, "Look at this before the commit, {files} read:\n");
        for (n, p) in stop.iter().enumerate() {
            let _ = writeln!(out, "{}", problem(n, p));
        }
        if let Some(more @ 1..) = answer["more"].as_u64() {
            let _ = writeln!(out, "And {more} more, once these are done.");
        }
        out.push_str("A warning: about half of them are worth a change. If it is right as it is, commit.\n");
    }
    if let Some(said) = unasked(answer) {
        let _ = writeln!(out, "{said}");
    }
    for path in answer["not_compared"].as_array().unwrap_or(&none).iter().filter_map(Value::as_str) {
        let _ = writeln!(out, "not compared, for want of what it was: {path}");
    }
    for f in answer["failed"].as_array().unwrap_or(&none).iter().filter_map(Value::as_str) {
        let _ = writeln!(out, "not looked at, {f}");
    }
    out
}

pub fn slow(answer: &Value) -> String {
    let mut out = format!("{}\n", answer["about"].as_str().unwrap_or(""));
    if answer["left"].as_u64() > Some(0) {
        return answer["note"].as_str().map_or(out.clone(), |note| format!("{out}{note}\n"));
    }
    if let Some(command) = answer["run"].as_str() {
        out += &format!("To count what your tests really repeat: {command}\n");
    }
    out.push('\n');
    let none = Vec::new();
    let found = answer["found"].as_array().unwrap_or(&none);
    for f in found {
        let part = |key: &str| f[key].as_str().unwrap_or("");
        out.push_str(&format!("{}:{}  {}\n       {}\n", part("path"), f["line"], part("in"), part("why")));
        for (label, key) in [("when:  ", "when"), ("grows: ", "grows"), ("do:    ", "do"), ("", "checked"), ("", "provided")] {
            if !part(key).is_empty() {
                out.push_str(&format!("       {label}{}\n", part(key)));
            }
        }
        for (i, p) in f["also"].as_array().unwrap_or(&none).iter().enumerate() {
            out.push_str(&format!("       {}{}:{}  {}\n", if i == 0 { "also:  " } else { "       " }, p["path"].as_str().unwrap_or(""), p["line"], p["in"].as_str().unwrap_or("")));
        }
        out.push('\n');
    }
    let files = &answer["searched"]["files"];
    if let Some(note) = answer["note"].as_str() {
        out.push_str(&format!("{note}\n"));
    }
    out + &match found.len() {
        _ if *files == 0 => "There is no file here that sci reads.\n".into(),
        0 => match answer["may_slow"].as_u64() {
            Some(0) => format!("nothing in {} outside tests\n", several(files, "file")),
            Some(n) => format!("nothing sure in {} outside tests; {n} {} may be slow, for an agent to open and sort: sci slow --list\n", several(files, "file"), if n == 1 { "function" } else { "functions" }),
            None => format!("nothing sure in {} outside tests; what may be slow, for an agent to sort: sci slow --list\n", several(files, "file")),
        },
        n => format!("{n} place{} in {} outside tests\n", if n == 1 { "" } else { "s" }, several(files, "file")),
    } + &not_read(&answer["searched"]["not_read"])
}

/// What a run showed, and what it could not show.
pub fn ran(answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let list = |f: &Value, key: &str| f[key].as_array().unwrap_or(&none).clone();
    for f in list(answer, "found") {
        let part = |key: &str| f[key].as_str().unwrap_or("").to_owned();
        out.push_str(&format!("{}:{}  {}\n       {}\n", part("path"), f["line"], part("in"), part("why")));
        for s in list(&f, "seen") {
            out.push_str(&format!("       - {}\n", s.as_str().unwrap_or("")));
        }
        for (label, key) in [("way:  ", "way"), ("grows:", "grows"), ("do:   ", "do")] {
            if !part(key).is_empty() {
                out.push_str(&format!("       {label} {}\n", part(key)));
            }
        }
        for p in list(&f, "also") {
            out.push_str(&format!("       also:  {}:{}  {}\n", p["path"].as_str().unwrap_or(""), p["line"], p["in"].as_str().unwrap_or("")));
        }
        out.push('\n');
    }
    let run = &answer["run"];
    out.insert_str(0, &failed(&run["failed"], run));
    out += &format!("the command ended with {}: {} in {} (a request, a job or a call made by a test)", run["end"].as_str().unwrap_or(""), several(&run["statements"], "statement"), several(&run["units"], "unit"));
    if run["unblamed"].as_u64() > Some(0) {
        out += &format!(", of which {} sent by tests, migrations or libraries are left out", run["unblamed"]);
    }
    if run["statements"] == 0 {
        return out + "\nnothing was counted: only Python programs that use SQLite are followed\n";
    }
    out.push('\n');
    let more = &run["more"];
    if let Some(end) = more["end"].as_str().filter(|e| e.starts_with("stopped")) {
        out += &format!("the second run was {end}\n");
    }
    out += &if more["copied"].as_u64() > Some(0) {
        format!("run again with ten times the rows of {}: {} added, {} % of what was sent before was sent again\n", many(list(more, "tables").len() as i64, "table", "tables"), many(more["copied"].as_i64().unwrap_or(0), "row", "rows"), more["reached"])
    } else {
        let most = &run["most"];
        let counted = most["seen"].as_str().map_or(String::new(), |seen| format!("counted in the one run, not proved to grow: {}:{}  {}: {seen}\n", most["path"].as_str().unwrap_or(""), most["line"], most["in"].as_str().unwrap_or("")));
        format!("not run with more rows, so no repeat is proved: {}\n{counted}", more["why"].as_str().unwrap_or(""))
    };
    out + &match (answer["note"].as_str(), list(answer, "found").len()) {
        (Some(note), _) => format!("{note}\n"),
        (_, n) => format!("{n} place{} found\n", if n == 1 { "" } else { "s" }),
    }
}

/// The first line, when the user's command failed: a test run that breaks is no clean run.
fn failed(code: &Value, run: &Value) -> String {
    match (code.as_i64(), run["statements"].as_u64()) {
        (None, _) => String::new(),
        (Some(code), Some(0)) => format!("your command failed, code {code}, before anything was sent to a database\n\n"),
        (Some(code), _) => format!("your command failed, code {code}: only what it sent is counted\n\n"),
    }
}

/// Before and after, in counts.
pub fn against(answer: &Value) -> String {
    let none = Vec::new();
    let list = |key: &str| answer[key].as_array().unwrap_or(&none);
    let pair = |v: &Value| if v[0] == v[1] { format!("{}", v[0]) } else { format!("{} → {}", v[0], v[1]) };
    let mut out = failed(&answer["failed"], &Value::Null);
    for f in list("found") {
        out += &format!("{}:{}  {}\n       sent {}: {}\n", f["path"].as_str().unwrap_or(""), f["line"], f["in"].as_str().unwrap_or(""), pair(&f["sent"]), f["statement"].as_str().unwrap_or(""));
    }
    for t in list("changed") {
        out += &format!("{}\n       statements {}, rows given {}\n", t["test"].as_str().unwrap_or(""), pair(&t["statements"]), pair(&t["rows"]));
    }
    for side in ["then", "now"] {
        if let Some(end) = answer["run"][side]["end"].as_str().filter(|e| e.starts_with("stopped")) {
            out += &format!("the run of the files {side} was {end}: only what it reached is compared\n");
        }
    }
    let tests = &answer["tests"];
    out += &format!("{} on both sides, {} changed ({} only before, {} only now)\n", several(&tests["both"], "test"), tests["changed"], tests["gone"], tests["new"]);
    out + &format!("with ten times the rows, from {}: statements {}, rows given {}\n", answer["against"].as_str().unwrap_or(""), pair(&answer["statements"]), pair(&answer["rows"]))
}

/// `all`: also each package whose public names are kept.
pub fn unused(report: &sci_dead::Report, all: bool) -> String {
    const GROUPS: [(&str, &str); 9] = [
        ("unused", "Nothing names it"),
        ("local_export", "Used, but only in its own file: `export` can go, the code stays"),
        ("small", "Nothing names it, a few lines each: constants, accessors, types exported for nobody"),
        ("chain", "Named only by code that nothing seems to use"),
        ("doubtful", "Nothing seems to use it, something speaks against it"),
        ("test_only", "Used by tests only"),
        ("dependency", "Dependencies that nothing imports"),
        ("parameter", "Parameters never read"),
        ("setting", "Settings read, never set nor documented"),
    ];
    let mut out = String::new();
    for (group, title) in GROUPS {
        let found: Vec<_> = report.found.iter().filter(|f| f.group == group).collect();
        if found.is_empty() {
            continue;
        }
        let lines: u32 = found.iter().map(|f| f.total).sum();
        let others: usize = found.iter().map(|f| f.others).sum();
        let title = if group == "local_export" && found.iter().all(|f| f.why.starts_with("only its entry in `module.exports`")) {
            "Used, but only in its own file: only its entry in `module.exports` can go, the code stays"
        } else {
            title
        };
        out.push_str(&format!("{title}: {}{}{}\n\n", found.len() + others, with_others(others), if lines > 0 { format!(", {}", many(i64::from(lines), "line", "lines")) } else { String::new() }));
        for f in found {
            let end = if f.end > f.line { format!("-{}", f.end) } else { String::new() };
            let safe = match (f.group, f.safe) {
                ("local_export", _) if f.why.starts_with("only its entry in `module.exports`") && (f.risky || f.check.iter().any(|c| c == sci_dead::MAYBE)) => "only its entry in `module.exports` can go, look before",
                ("local_export", _) if f.why.starts_with("only its entry in `module.exports`") => "only its entry in `module.exports` can go",
                ("local_export", _) if f.risky || f.check.iter().any(|c| c == sci_dead::MAYBE) => "only `export` can go, look before",
                ("local_export", _) => "only `export` can go",
                ("small", _) if f.check.is_empty() => "removed with --all only",
                (_, true) => "safe to remove",
                (_, false) => "look before removing",
            };
            out.push_str(&format!("{}:{}{end}  {} ({}, {safe})\n       {}\n", f.path, f.line, f.name, f.kind, f.why));
            for check in f.check.iter().take(3) {
                out.push_str(&format!("       look: {check}\n"));
            }
            if !f.falls_with.is_empty() {
                let shown: Vec<_> = f.falls_with.iter().take(5).map(String::as_str).collect();
                let rest = f.falls_with.len() - shown.len();
                let all = if f.total > f.lines { format!(": {} in all", many(i64::from(f.total), "line", "lines")) } else { String::new() };
                out.push_str(&format!("       falls with it: {}{}{all}\n", shown.join(", "), if rest > 0 { format!(" and {rest} more") } else { String::new() }));
            }
        }
        out.push('\n');
    }
    // A rate says nothing of a few.
    if report.found.iter().filter(|f| f.safe && !matches!(f.group, "local_export" | "small")).count() >= 10 {
        out.push_str(&format!("Of 100 things called safe to remove here, readers would remove {REMOVED}: look at each in the patch.\n"));
    }
    out.push_str(&format!("{} read as code, {} searched for names\n", many(report.files_read as i64, "file", "files"), many(report.files_searched as i64, "file", "files")));
    if !report.theirs.is_empty() {
        out.push_str(&format!("{} of other people's code, by {} folder or {} licence: searched for names, never told nor changed\n", many(report.theirs.len() as i64, "more file", "more files"), if report.theirs.len() == 1 { "its" } else { "their" }, if report.theirs.len() == 1 { "its" } else { "their" }));
    }
    if !report.held_back.is_empty() {
        let parts: Vec<_> = GROUPS.iter().filter_map(|(g, t)| report.held_back.get(g).map(|n| format!("{n} {}", t[..1].to_lowercase() + &t[1..]))).collect();
        out.push_str(&format!("Less sure, shown by --all: {}\n", parts.join("; ")));
    }
    let brief = !all && report.libraries.len() > 1;
    if brief {
        out.push_str(&format!("{} packages are offered to other projects, by their manifests: their public names are kept. --all lists them\n", report.libraries.len()));
    }
    for library in report.libraries.iter().filter(|_| !brief) {
        out.push_str(&format!("{}: {}. Its public names are kept.\n", library.manifest, library.why));
    }
    if report.offered > 0 {
        let (names, are) = (many(report.offered as i64, "public name", "public names"), if report.offered == 1 { "is" } else { "are" });
        let app = if report.libraries.iter().any(|l| l.manifest.ends_with("package.json")) { ": if it is an application, `\"private\": true` in package.json says so" } else { "" };
        out.push_str(&format!("{names} that nothing here uses {are} kept for its users{app}\n"));
    }
    out + &not_read(&report.not_read.clone().into())
}

/// Of what stays for the users that a package may have, how many are written.
const OPEN: usize = 10;

/// What `sci unused` takes out: a diff that `git apply` reads, and the rest as comments.
pub fn trimmed(answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let list = |key: &str| answer[key].as_array().unwrap_or(&none);
    let at = |f: &Value| format!("{}:{} {}", f["path"].as_str().unwrap_or(""), f["line"], f["name"].as_str().unwrap_or(""));
    let only_export = |g: &Value| if g["why"].as_str().unwrap_or("").starts_with("only its entry in `module.exports`") { "only its entry in `module.exports`" } else { "only the word `export`" };
    for g in list("gone") {
        let (kind, id) = (g["kind"].as_str().unwrap_or(""), g["id"].as_str().unwrap_or(""));
        out += &match (g["fell"].as_bool(), kind) {
            (Some(true), _) if g["with"].is_null() => format!("# then, once these are gone, {} ({kind})\n", at(g)),
            (Some(true), _) => format!("#   then {} ({kind})\n", at(g)),
            (_, "export") => format!("# {id} {} ({})\n", at(g), only_export(g)),
            _ => format!("# {id} {} ({kind}): {}\n", at(g), g["why"].as_str().unwrap_or("")),
        };
        for test in g["tests"].as_array().unwrap_or(&none).iter().filter_map(Value::as_str) {
            out += &format!("#     with its test {test}\n");
        }
        for told in g["told"].as_array().unwrap_or(&none).iter().filter_map(Value::as_str) {
            out += &format!("#     {told}\n");
        }
    }
    for k in list("kept") {
        out += &format!("# kept, to remove by hand: {}: {}\n", at(k), k["why"].as_str().unwrap_or(""));
    }
    let open = list("open");
    if !open.is_empty() {
        out += &format!("# {} left, {}. `--only <id>` takes one:\n", open.len(), sci_dead::MAYBE);
        for g in open.iter().take(OPEN) {
            out += &format!("#   {} {} ({})\n", g["id"].as_str().unwrap_or(""), at(g), if g["kind"] == "export" { only_export(g) } else { g["kind"].as_str().unwrap_or("") });
        }
        if open.len() > OPEN {
            out += &format!("#   and {} more: --json gives them all\n", open.len() - OPEN);
        }
    }
    for u in list("undone") {
        out += &format!("# kept, your command fails without it: {}: {}\n", u["place"].as_str().unwrap_or(""), u["said"].as_str().unwrap_or(""));
    }
    for id in list("unknown").iter().filter_map(Value::as_str) {
        out += &format!("# {id}: nothing to remove has this id: read `sci unused --patch` again\n");
    }
    let applied = answer["applied"] == true;
    if !applied {
        out += answer["diff"].as_str().unwrap_or("");
    }
    if let Some(warning) = answer["warning"].as_str() {
        out += &format!("# {warning}\n");
    }
    if answer["all"] == false {
        out += "# only what `sci unused` lists as safe to remove: --all adds the rest\n";
    }
    let how = match (applied, answer["checked"] == true) {
        (true, _) if list("gone").is_empty() => "nothing is written",
        (true, true) => "accepted by your command: read `git diff`",
        (true, false) => "written, not built by sci: build, run your tests, then read `git diff`",
        _ => "proposed: --apply in place of --patch writes it, with --check \"<your build and test command>\" only what passes",
    };
    let gone = list("gone");
    // The figure of the list, then what the files lose.
    let own: u64 = gone.iter().filter(|g| g["kind"] != "export").filter_map(|g| g["lines"].as_u64()).sum();
    let of = if own > 0 { format!(", {} of their own", many(own as i64, "line", "lines")) } else { String::new() };
    out + &format!("# {} removed{}{of}, {} in all, {}; {how}\n", gone.len(), with_others(gone.iter().filter(|g| g["fell"] == true).count()), fewer(&answer["removes"]), several(&answer["files"], "whole file"))
}

/// Of a count, those that go because their last user does.
fn with_others(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => " (1 falls with another)".into(),
        n => format!(" ({n} fall with others)"),
    }
}

/// The diffs, that `patch -p1` or `git apply` reads, and the rest as comments.
/// Families without a correction, told with their differences.
const TOLD: usize = 10;
/// How many of the small repetitions of a change are named.
const SMALL: usize = 5;

fn fewer(lines: &Value) -> String {
    match lines.as_i64().unwrap_or(0) {
        n if n < 0 => format!("{} more", many(-n, "line", "lines")),
        n => format!("{} less", many(n, "line", "lines")),
    }
}

fn many(n: i64, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

pub fn fix(answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let list = |key: &str| answer[key].as_array().unwrap_or(&none);
    let words = |of: &Value| of.as_array().unwrap_or(&none).iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let held = list("held").iter().map(|f| (f, true));
    for (f, shown) in list("fixes").iter().map(|f| (f, answer["applied"] == false)).chain(held) {
        out.push_str(&format!("# {}\n", words(&f["places"]).join("\n# ")));
        out.push_str(&format!("# {}, {}\n", f["how"].as_str().unwrap_or(""), fewer(&f["removes"])));
        if let Some(built) = f["built"].as_str() {
            out.push_str(&format!("# {built}\n"));
        }
        let comments = words(&f["comments"]);
        for comment in comments.iter().take(3) {
            out.push_str(&format!("# a comment goes with it: {comment}\n"));
        }
        if comments.len() > 3 {
            out.push_str(&format!("# and {} more\n", comments.len() - 3));
        }
        for left in words(&f["left"]) {
            out.push_str(&format!("# left as it is: {left}\n"));
        }
        if shown {
            out.push_str(f["diff"].as_str().unwrap_or(""));
        }
        out.push('\n');
    }
    for f in list("questions") {
        let name = f["name"].as_str().unwrap_or("");
        out.push_str(&format!("# {}\n# {}, {}\n", words(&f["places"]).join("\n# "), f["how"].as_str().unwrap_or(""), fewer(&f["removes"])));
        let names = words(&f["names"]);
        let some = if names.is_empty() { String::new() } else { format!(" ({}?)", names.join(", ")) };
        let diff = f["diff"].as_str();
        let yet = if diff.is_some() { "it is its name in the diff only" } else { "it has no name yet" };
        let what = if f["named"] == true { format!("say where {name} goes") } else { format!("say what {name} does, {yet}{some}") };
        let comments = words(&f["comments"]);
        for comment in comments.iter().take(3) {
            out.push_str(&format!("# a comment goes with it: {comment}\n"));
        }
        if comments.len() > 3 {
            out.push_str(&format!("# and {} more\n", comments.len() - 3));
        }
        for line in sci_app::asked_values(&words(&f["values"]), &words(&f["differs"])) {
            out.push_str(&format!("# {line}\n"));
        }
        out.push_str(&format!("# {what}: `sci fix --name '{}'`{}\n", f["ask"].as_str().unwrap_or(""), f["hint"].as_str().unwrap_or("")));
        match diff {
            Some(diff) => out.push_str(&format!("{diff}\n")),
            None => {
                let unread = words(&f["unread"]);
                if unread.is_empty() {
                    out.push_str("# no diff yet: the code does not say the types that are asked\n\n");
                } else {
                    for line in &unread {
                        out.push_str(&format!("# {line}\n"));
                    }
                    out.push('\n');
                }
            }
        }
    }
    for id in words(&answer["unknown"]) {
        out.push_str(&format!("# {id}: no correction has this id, its code has changed or is not there: read `sci fix` again\n"));
    }
    for f in list("undone") {
        let why = match f["by"].as_str() {
            Some(by) => format!("not given, {by} refuses it"),
            None => "taken back, your command fails with it".to_owned(),
        };
        out.push_str(&format!("# {}\n# {why}: {}\n{}\n", words(&f["places"]).join("\n# "), f["said"].as_str().unwrap_or(""), f["diff"].as_str().unwrap_or("")));
    }
    // Left to who reads this, in few words, those that sci cannot write first: --json has all of them.
    let (left, known): (Vec<&Value>, Vec<&Value>) = list("refused").iter().partition(|f| f["brief"].is_object());
    for (i, f) in left.iter().chain(&known).take(TOLD).enumerate() {
        let brief = &f["brief"];
        if i == 0 && !left.is_empty() {
            out.push_str(&format!("# No correction for these. {}\n", sci_fix::brief::ASK));
        }
        if i == left.len() {
            out.push_str("# Not proposed, and why:\n");
        }
        out.push_str(&format!("{}. {}\n", i + 1, words(if brief.is_object() { &brief["places"] } else { &f["places"] }).join(", ")));
        out.push_str(&format!("   {}\n", f["why"].as_str().unwrap_or("")));
        for line in words(&brief["differs"]) {
            out.push_str(&format!("   {line}\n"));
        }
        if brief["ask"].as_str().is_some_and(|a| a.ends_with(sci_fix::brief::TEST)) {
            out.push_str(&format!("   {}\n", sci_fix::brief::TEST));
        }
    }
    let unsure = ["fixes", "questions"].iter().flat_map(|k| list(*k)).any(|f| f["unsure"].as_str().is_some());
    let done = if answer["checked"] == true { "written, each accepted by your command: read `git diff`" } else if answer["applied"] == true { "written: run your tests, then read `git diff`" } else if unsure { "proposed: `sci fix --apply --check \"<your tests>\"` writes them" } else { "proposed: `sci fix --apply` writes them" };
    if !list("fixes").is_empty() || !list("questions").is_empty() {
        out.push_str(&format!("# {}\n", answer["built"].as_str().unwrap_or("")));
    }
    if !list("held").is_empty() {
        out.push_str(&format!("# {} shown and not written. {}\n", many(list("held").len() as i64, "correction", "corrections"), answer["held_why"].as_str().unwrap_or("")));
    }
    if !list("questions").is_empty() {
        out.push_str(&format!("# {} for a name: `sci fix --apply --name <id>=<name>`\n", many(list("questions").len() as i64, "correction waits", "corrections wait")));
    }
    // Said only when this run wrote one: otherwise nothing here is written yet.
    if answer["applied"] == true && !list("fixes").is_empty() {
        if let Some(n) = answer["next"].as_i64() {
            out.push_str(&format!("# {} possible since these are written: `sci fix` shows what\n", many(n, "more is", "more are")));
        }
    }
    for note in ["note", "stopped", "warning"].iter().filter_map(|key| answer[key].as_str()) {
        out.push_str(&format!("# {note}\n"));
    }
    let refused = match list("refused").len() as i64 {
        // Those that were not named were not looked at.
        0 if answer["named"] == true => "the other families were not looked at".to_owned(),
        n if n > TOLD as i64 => format!("{} without a correction, {TOLD} of them above (--json has all)", many(n, "family", "families")),
        n => format!("{} without a correction", many(n, "family", "families")),
    };
    out.push_str(&format!("# {} {done}; {}; {refused}\n", many(list("fixes").len() as i64, "correction", "corrections"), fewer(&answer["removed"])));
    out
}

/// The lines of a list, under the file of each.
fn groups(line: &mut impl FnMut(String), groups: &[Value]) {
    for group in groups {
        line(format!("# {}", group["path"].as_str().unwrap_or("")));
        group["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).for_each(|l| line(l.to_owned()));
    }
}

pub fn text(tool: Tool, answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let list = |key: &str| answer[key].as_array().unwrap_or(&none);
    let mut line = |text: String| writeln!(out, "{text}").expect("writing to a string");
    if let Some(warning) = answer["warning"].as_str() {
        line(format!("{warning}\n"));
    }
    match tool {
        Tool::Find => {
            if let Some(about) = answer["about"].as_str() {
                line(about.into());
            }
            line(answer["advice"].as_str().unwrap_or("").into());
            if let Some(draft) = answer["draft"].as_str() {
                line(draft.into());
            }
            let told = answer["sure"] == true;
            // The advice names up to three when none is sure.
            let named = if answer["advice"].as_str().is_some_and(|a| a.contains("The closest, to open before you write it again")) { 3 } else { 1 };
            let others: Vec<String> = list("found").iter().skip(named).filter(|_| !told).map(place).collect();
            if !others.is_empty() {
                line(format!("Less close: {}", others.join(", ").replace("  ", " ")));
            }
            for found in list("found").iter().filter(|_| told) {
                line(format!("\n{}  {}", sure(found), place(found)));
                if let Some(why) = found["why"].as_str() {
                    line(format!("       {why}"));
                }
            }
            if let Some(source) = list("found").first().and_then(|f| f["source"].as_str()) {
                line(format!("\n{source}"));
            }
            if !list("does").is_empty() {
                line("\nmay do these lines of the draft:".into());
            }
            for one in list("does") {
                line(format!("{}-{}  {}", one["of"][0], one["of"][1], place(one)));
            }
            if !list("parts").is_empty() {
                line("\nmay do a part of it:".into());
            }
            for part in list("parts") {
                line(format!("{}  {}", sure(part), place(part)));
            }
            let least = 0.20;
            let known: Vec<&Value> = list("libraries").iter().filter(|f| f["chance"].as_f64().unwrap_or(0.0) >= least).collect();
            if !known.is_empty() {
                line("\nfrom libraries:".into());
            }
            for f in known {
                let (name, about) = (f["name"].as_str(), f["about"].as_str());
                line(format!("{}  {}  {}", sure(f), name.unwrap_or(""), linked(about.unwrap_or(""))));
            }
            if let Some(aside) = answer["searched"]["not_searched"].as_array().filter(|a| !a.is_empty()) {
                let parts: Vec<String> = aside
                    .iter()
                    .map(|item| {
                        let files = if item["count"].as_u64() == Some(1) { "file" } else { "files" };
                        if let Some(langs) = item["langs"].as_array() {
                            let langs: Vec<&str> = langs.iter().filter_map(Value::as_str).collect();
                            format!("{} {files} in {}", item["count"], langs.join(", "))
                        } else {
                            let folder = item["folder"].as_str().map_or(String::new(), |f| format!(" ({f})"));
                            let what = item["what"].as_str().unwrap_or("");
                            let of = if what == Skipped::Vendored.word() { "of " } else { "" };
                            format!("{} {files} {of}{what}{folder}", item["count"])
                        }
                    })
                    .collect();
                line(format!("Not searched: {}", parts.join(", ")));
            }
        }
        Tool::Check if answer["list"].is_array() => {
            let names = lost_names(answer);
            if !names.is_empty() {
                line(names);
            }
            if let Some(how) = answer["how"].as_str() {
                line(format!("{how}\n"));
            }
            groups(&mut line, list("list"));
            let (total, shown) = (answer["total"].as_u64().unwrap_or(0), sci_app::list::CHANGE as u64);
            line(match total {
                0 => "Nothing in these changes may be written elsewhere too.".into(),
                _ if total > shown => format!("\nThe {shown} surest of {total} that touch these changes. The others: sci duplicates --list <file>"),
                _ => format!("\nThat is all that touches these changes: {total}."),
            });
        }
        Tool::Check => {
            let names = lost_names(answer);
            if !names.is_empty() {
                line(names);
            }
            for b in list("broken") {
                line(no_longer(b) + "\n");
            }
            if !list("alerts").is_empty() {
                line(format!("True {} times in 100: both do the same job.\nWorth a change: the figure before each, of 100 like it.\n", sci_app::measured::REUSE.holds));
            }
            for alert in list("alerts") {
                let twin = &alert["repeats"];
                line(format!("{}  {}", sure(twin), place(alert)));
                line(format!("       repeats {}", place(twin)));
                for other in alert["also"].as_array().unwrap_or(&none) {
                    let (path, name) = (other["path"].as_str(), other["name"].as_str());
                    line(format!(
                        "       and     {}:{}  {}",
                        path.unwrap_or(""),
                        other["line"],
                        name.unwrap_or("")
                    ));
                }
                line(format!("       {}", twin["why"].as_str().unwrap_or("")));
                line(format!("       {}\n", alert["fix"].as_str().unwrap_or("")));
                if let Some(before) = alert["correction"]["before"].as_str() {
                    line(format!("       {before}"));
                }
                match (alert["correction"]["diff"].as_str(), alert["correction"]["choose"].as_str()) {
                    (Some(diff), _) => line(diff.into()),
                    (None, Some(choose)) => line(format!("       {choose}\n")),
                    _ => {}
                }
            }
            // They stop nobody, and are named: whoever wrote one may not know of the other.
            let small = list("small");
            if !small.is_empty() {
                line("Alike too, with little to win by itself:".into());
                let at = |p: &Value| format!("{}:{}  {}", p["path"].as_str().unwrap_or(""), p["line"], p["name"].as_str().unwrap_or(""));
                small.iter().take(SMALL).for_each(|s| line(format!("       {}  repeats  {}", at(s), at(&s["repeats"]))));
                if small.len() > SMALL {
                    line(format!("       and {} more (--json)", small.len() - SMALL));
                }
                line(String::new());
            }
            for file in list("unread") {
                line(format!("not read in full: {}", file["path"].as_str().unwrap_or("")));
            }
            if let Some(said) = unasked(answer) {
                line(said);
            }
            for file in list("not_compared") {
                line(format!("not compared, for want of what it was: {}", file.as_str().unwrap_or("")));
            }
            line(format!(
                "{} in {}: {} to look at, {} small and {} more in tests (--json)",
                several(&answer["checked"]["functions"], "new or changed function"),
                several(&answer["checked"]["files"], "file"),
                list("alerts").len(),
                list("small").len(),
                list("tests").len()
            ));
            if answer["checked"]["files"] != 0 {
                line("What else in these changes may be written twice, to open and judge: sci check --list".into());
            }
        }
        Tool::Callers => {
            let call = |c: &Value, mark: &str| {
                let name = c["in"].as_str().unwrap_or("");
                let place = format!("{}:{}", c["path"].as_str().unwrap_or(""), c["line"]);
                if name.is_empty() { format!("  {mark} {place}") } else { format!("  {mark} {place}  {name}") }
            };
            // Calls that could not be linked belong to the name, not to
            // each definition: with several, their number is said once below.
            let many = list("found").len() > 1;
            for f in list("found") {
                let count = f["count"].as_u64().unwrap_or(0);
                // Calls through an interface may land here: they count, unsure.
                let through: u64 = f["through"].as_array().into_iter().flatten().map(|t| t["count"].as_u64().unwrap_or(0)).sum();
                let total = count + through;
                let calls = match f["sure"].as_u64() {
                    None if through == 0 => several(&f["count"], "call"),
                    sure => {
                        let sure = sure.unwrap_or(count);
                        let loose = if many { 0 } else { f["not_linked"].as_u64().unwrap_or(0) };
                        let parts = [(total - sure, "likely"), (loose, "not linked")];
                        let parts = parts.iter().filter(|p| p.0 > 0).map(|(n, what)| format!(", {n} {what}"));
                        format!("{sure} sure{}", parts.collect::<String>())
                    }
                };
                let replaces = f["replaces"].as_object().map_or_else(String::new, |r| format!(" (the default: {}:{} replaces it)", r["path"].as_str().unwrap_or(""), r["line"]));
                let variants = match f["variants"].as_u64() {
                    Some(n) if n > 1 => format!(" (one of {n} variants, the build chooses)"),
                    _ => String::new(),
                };
                line(format!("{}:{}  {}  ({calls}){variants}{replaces}", f["path"].as_str().unwrap_or(""), f["line"], f["name"].as_str().unwrap_or("")));
                let callers = f["callers"].as_array().unwrap_or(&none);
                for c in callers {
                    line(call(c, if c["sure"] == false { "?" } else { " " }));
                }
                if count as usize > callers.len() {
                    line(format!("    and {} more", count as usize - callers.len()));
                }
                for t in f["through"].as_array().into_iter().flatten() {
                    line(format!("    through {}:", t["name"].as_str().unwrap_or("")));
                    let mine = t["callers"].as_array().unwrap_or(&none);
                    for c in mine {
                        line(call(c, "?"));
                    }
                    let mine_count = t["count"].as_u64().unwrap_or(0);
                    if mine_count as usize > mine.len() {
                        line(format!("    and {} more", mine_count as usize - mine.len()));
                    }
                }
                let named = f["named"].as_array().unwrap_or(&none);
                if !named.is_empty() {
                    line("    named, not called:".into());
                    for place in named {
                        let text = if place["made"] == true { format!("may be put together by a macro: {}", place["text"].as_str().unwrap_or("")) } else { place["text"].as_str().unwrap_or("").to_owned() };
                        let at = format!("{}:{}  {}", place["path"].as_str().unwrap_or(""), place["line"], text);
                        if place["sure"] == false { line(format!("      ? {at}")) } else { line(format!("        {at}")) }
                    }
                    if let Some(more) = f["named_more"].as_u64().filter(|n| *n > 0) {
                        let docs = match f["named_documents"].as_u64() {
                            Some(d) if d > 0 => format!(", {d} of them in documents"),
                            _ => String::new(),
                        };
                        line(format!("        and {more} more{docs}"));
                    }
                }
                line(String::new());
            }
            let shared = answer["named"].as_array().unwrap_or(&none);
            if !shared.is_empty() {
                line("named, of one of these:".into());
                for place in shared {
                    let text = if place["made"] == true { format!("may be put together by a macro: {}", place["text"].as_str().unwrap_or("")) } else { place["text"].as_str().unwrap_or("").to_owned() };
                    let at = format!("{}:{}  {}", place["path"].as_str().unwrap_or(""), place["line"], text);
                    if place["sure"] == false { line(format!("  ? {at}")) } else { line(format!("    {at}")) }
                }
                if let Some(more) = answer["named_more"].as_u64().filter(|n| *n > 0) {
                    let docs = match answer["named_documents"].as_u64() {
                        Some(d) if d > 0 => format!(", {d} of them in documents"),
                        _ => String::new(),
                    };
                    line(format!("    and {more} more{docs}"));
                }
                line(String::new());
            }
            let loose = &answer["not_linked"];
            if let Some(calls) = loose["calls"].as_array() {
                if many {
                    line(format!("not linked: {} by that name whose target sci could not find; read them before saying that nobody calls it", several(&loose["count"], "call")));
                } else {
                    line("not linked: calls by that name whose target sci could not find; read them before saying that nobody calls it".into());
                }
                calls.iter().for_each(|c| line(call(c, "?")));
                match loose["count"].as_u64().unwrap_or(0) as usize - calls.len() {
                    0 => line(String::new()),
                    more => line(format!("    and {more} more\n")),
                }
            }
            if let Some(comp) = answer["component"].as_object() {
                line(format!("component in {}", comp["path"].as_str().unwrap_or("")));
                let uses = answer["uses"].as_array().unwrap_or(&none);
                if uses.is_empty() && answer["uses_more"].as_u64().unwrap_or(0) == 0 {
                    line("    nothing imports it".into());
                } else {
                    for u in uses {
                        line(call(u, if u["sure"] == false { "?" } else { " " }));
                    }
                    if let Some(more) = answer["uses_more"].as_u64().filter(|n| *n > 0) {
                        line(format!("    and {more} more"));
                    }
                }
                let places: Vec<String> = list("written_in").iter().map(|p| format!("{}:{}", p["path"].as_str().unwrap_or(""), p["line"])).collect();
                let more = if answer["written_more"].as_u64().unwrap_or(0) > 0 { " …" } else { "" };
                if !places.is_empty() {
                    line(format!("its name is written in: {}{more}", places.join(", ")));
                }
                for why in list("left_out_why") {
                    if let Some(folder) = why["folder"].as_str() {
                        line(format!("`{folder}` is taken for {}: not read", why["what"].as_str().unwrap_or("")));
                    } else if let Some(lang) = why["lang"].as_str() {
                        line(format!("{lang}: not read as code"));
                    }
                }
            } else if let Some(at) = answer["declared"].as_object() {
                let places: Vec<String> = list("written_in").iter().map(|p| format!("{}:{}", p["path"].as_str().unwrap_or(""), p["line"])).collect();
                let more = if answer["written_more"].as_u64().unwrap_or(0) > 0 { " …" } else { "" };
                line(format!("declared in {}:{}", at["path"].as_str().unwrap_or(""), at["line"]));
                if !places.is_empty() {
                    line(format!("its name is written in: {}{more}", places.join(", ")));
                }
                for why in list("left_out_why") {
                    if let Some(folder) = why["folder"].as_str() {
                        line(format!("`{folder}` is taken for {}: not read", why["what"].as_str().unwrap_or("")));
                    } else if let Some(lang) = why["lang"].as_str() {
                        line(format!("{lang}: not read as code"));
                    }
                }
            } else if let Some(at) = answer["elsewhere"].as_object() {
                line(format!("no `{}` in `{}`; there is one in {}:{}", at["name"].as_str().unwrap_or(""), at["in"].as_str().unwrap_or(""), at["path"].as_str().unwrap_or(""), at["line"]));
            } else if let Some(name) = answer["no_definition"].as_str() {
                let places: Vec<String> = list("written_in").iter().map(|p| format!("{}:{}", p["path"].as_str().unwrap_or(""), p["line"])).collect();
                let more = if answer["written_more"].as_u64().unwrap_or(0) > 0 { " …" } else { "" };
                line(format!("no definition of `{name}` was read; its name is written in: {}{more}", places.join(", ")));
                for why in list("left_out_why") {
                    if let Some(folder) = why["folder"].as_str() {
                        line(format!("`{folder}` is taken for {}: not read", why["what"].as_str().unwrap_or("")));
                    } else if let Some(lang) = why["lang"].as_str() {
                        line(format!("{lang}: not read as code"));
                    }
                }
            }
            if answer["component"].is_null() {
                line(format!("{} of that name; ? marks a call that is not sure", answer["total"]));
            }
        }
        Tool::Audit => {
            for (n, p) in list("problems").iter().enumerate() {
                line(problem(n, p));
            }
            list("failed").iter().filter_map(Value::as_str).for_each(|f| line(format!("not looked at, {f}")));
            let (shown, total) = (list("problems").len() as u64, answer["total"].as_u64().unwrap_or(0));
            let files = several(&answer["searched"]["files"], "file");
            let (held, kept) = (&answer["held_back"], several(&answer["less_sure"], "thing"));
            line(match total {
                0 if held.is_object() => format!("Nothing sure enough to state: {files} read."),
                0 if answer["less_sure"].as_u64() > Some(0) => format!("Nothing worth your time here: {files} read, {} less sure: --all", answer["less_sure"]),
                0 => format!("Nothing worth your time here: {files} read."),
                _ if shown < total => format!("{shown} of {total} shown, about {} to win in all; {files} read. `--limit {}` shows more.", several(&answer["lines"], "line"), total.min(100)),
                _ => format!("{}, about {} to win; {files} read.", several(&answer["total"], "problem"), several(&answer["lines"], "line")),
            });
            if held.is_object() {
                let at: Vec<&str> = held["at"].as_array().unwrap_or(&none).iter().filter_map(Value::as_str).take(2).collect();
                let more = match held["places"].as_u64().unwrap_or(0) as usize {
                    n if n > at.len() => format!(" and {} more", several(&json!(n - at.len()), "place")),
                    _ => String::new(),
                };
                line(format!("Held back, less sure: {kept}, the largest about {} at {}{more}. `--all` shows them.", several(&held["lines"], "line"), at.join(" and ")));
            }
            if total == 0 {
                line("Repeated and unused code is told here; `sci slow` looks for slow code.".into());
            }
            if list("problems").iter().any(|p| p["kind"] == "copy") {
                line("`sci fix <file>` gives the corrections it can write.".into());
            }
            if let Some(note) = answer["note"].as_str() {
                line(note.into());
            }
        }
        Tool::Slow => line(self::list(answer).trim_end().to_owned()),
        Tool::Duplicates if answer["how"].is_string() => {
            line(format!("{}\n", answer["how"].as_str().unwrap_or("")));
            groups(&mut line, list("list"));
            let total = answer["total"].as_u64().unwrap_or(0);
            line(match answer["next"].as_u64() {
                Some(next) => format!("\nThe {next} surest of {total} were given: `--skip {next}` gives the next ones."),
                None if list("list").is_empty() => format!("Nothing more: the list has {total}."),
                None => format!("\nThat is all: {total}."),
            });
            if let Some(note) = answer["note"].as_str() {
                line(note.into());
            }
        }
        Tool::Duplicates => {
            if !list("families").is_empty() {
                line("True 99 times in 100: they are the copies that are said.\nWorth a change: the figure before each, of 100 like it in a project of this size.\nBoth are shares that readers found, for the kind; the order is what sci believes of each.\n".into());
            }
            for f in list("families") {
                line(format!(
                    "{}  {} copies of {}: {}{}",
                    sure(f),
                    f["count"],
                    several(&f["statements"], "statement"),
                    if f["not_all"] == true { "alike but for what is said below" } else if f["looks"] == true { "look alike" } else { alike(f["kind"].as_str().unwrap_or("")) },
                    if f["rank"] == "either" { ", alternatives of one build" } else { "" }
                ));
                let places = f["places"].as_array().unwrap_or(&none);
                for p in places {
                    line(format!("       {}", place(p)));
                }
                let more = f["count"].as_u64().unwrap_or(0) as usize - places.len();
                if more > 0 {
                    line(format!("       and {more} more"));
                }
                for p in f["also"].as_array().unwrap_or(&none) {
                    line(format!("       a part of it: {}", place(p)));
                }
                if f["part"] == true {
                    if f["part_of"].is_object() {
                        let held = &f["part_of"];
                        let (path, name) = (held["path"].as_str().unwrap_or(""), held["name"].as_str().unwrap_or(""));
                        let (from, to) = (held["lines"][0].as_u64().unwrap_or(0), held["lines"][1].as_u64().unwrap_or(held["lines"][0].as_u64().unwrap_or(0)));
                        // An entry is never said to be part of itself.
                        let itself = places.first().is_some_and(|p| p["path"].as_str().unwrap_or("") == path && p["lines"][0].as_u64() == Some(from) && p["lines"][1].as_u64().unwrap_or(from) == to && p["name"].as_str().unwrap_or("") == name);
                        if !itself {
                            let span = if from == to { format!("{from}") } else { format!("{from}-{to}") };
                            if name.is_empty() {
                                // Held by the top of a file, which has no name: the place is enough.
                                line(format!("       part of {path}:{span}"));
                            } else {
                                line(format!("       part of {path}:{span}  {name}"));
                            }
                        }
                    }
                }
                if let Some(why) = f["why"].as_str() {
                    line(format!("       {why}"));
                }
                line(String::new());
            }
            if !list("data").is_empty() {
                line("The same constants, settings or rules in several places, those whose correction changes most first.\n".into());
            }
            for f in list("data") {
                let words = |key: &str| f[key].as_array().unwrap_or(&none).iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
                let what = sci_app::rules::what(f["what"].as_str().unwrap_or(""), f["joined"].as_u64().unwrap_or(1));
                line(format!("-      {what} in {} places: {}", f["count"], words("shares").join(", ")));
                let places = f["places"].as_array().unwrap_or(&none);
                places.iter().for_each(|p| line(format!("       {}", place(p))));
                match f["count"].as_u64().unwrap_or(0) as usize - places.len() {
                    0 => {}
                    more => line(format!("       and {more} more")),
                }
                let drift = words("drift");
                for d in sci_app::rules::differs(&drift) {
                    line(format!("       {d}"));
                }
                if let Some(home) = f["home"].as_str() {
                    line(format!("       {home}"));
                }
                line(match (f["read"]["useful"].as_f64(), f["read"]["of"].as_f64()) {
                    (Some(useful), Some(of)) => format!("       readers found {:.0} of 100 such answers useful", useful / of * 100.0),
                    _ => "       how often such an answer is useful is not known: too few read".into(),
                });
                line(String::new());
            }
            let (shown, total) = (list("families").len() as u64, answer["total"].as_u64().unwrap_or(0));
            // Parts are shown with the one that holds them saved down: they are not places to merge.
            let parts = list("families").iter().filter(|f| f["part_of"].is_object()).count() as u64;
            let mut end = match total {
                0 => format!("Nothing worth merging in {}.", several(&answer["searched"]["functions"], "function")),
                _ if parts > 0 => format!("{} to merge; {shown} shown, {parts} of them parts of another; about {} to remove.", several(&answer["total"], "place"), several(&answer["saved"], "statement")),
                _ => format!("{} to merge, {shown} shown; about {} to remove.", several(&answer["total"], "place"), several(&answer["saved"], "statement")),
            };
            if shown - parts < total {
                if shown >= 200 {
                    end += &format!(" The first {shown} are shown; `sci duplicates <folder>` shows the rest by folder.");
                } else {
                    end += &format!(" `--limit {}` shows more.", total.min(200));
                }
            }
            match answer["left_out"].as_u64().unwrap_or(0) {
                0 => {}
                n => end += &format!(" Seldom worth it, shown by `--all`: {n}."),
            }
            match (list("data").len() as u64, answer["data_total"].as_u64().unwrap_or(0)) {
                (_, 0) => match answer["data_left_out"].as_u64().unwrap_or(0) {
                    0 => {}
                    n => end += &format!(" Constants and rules written several times, shown by `--all`: {n}."),
                },
                (0, total) => end += &format!(" Constants and rules written several times, shown by `--all`: {total}."),
                (all, total) if all == total => end += &format!(" Constants and rules written several times: {total}."),
                (some, total) => end += &format!(" Constants and rules written several times: {total}, {some} shown."),
            }
            if let Some(aside) = answer["not_compared"].as_object() {
                let of = |(why, n): (&String, &Value)| format!("{n} ({why})");
                end += &format!(" Files not compared: {}.", aside.iter().map(of).collect::<Vec<_>>().join(", "));
            }
            if let Some(note) = answer["note"].as_str() {
                line(note.into());
            }
            if answer["searched"]["files"] == 0 {
                end = "There is no file here that sci reads.".into();
            }
            line(end);
        }
    }
    // `find` ends with its own line on what was not searched.
    let tail = if tool == Tool::Find && answer["searched"]["not_searched"].as_array().is_some_and(|a| !a.is_empty()) {
        String::new()
    } else {
        not_read(&answer["searched"]["not_read"])
    };
    out + &tail
}

/// Silence is not a clean result for what nothing here reads.
fn not_read(other: &Value) -> String {
    other.as_str().map_or(String::new(), |other| format!("Not read as code: {other}.\n"))
}

pub fn index(app: &App, ready: &Ready, as_json: bool) {
    let lines: u64 = ready
        .functions
        .files
        .iter()
        .map(|f| u64::from(f.1.lines))
        .sum();
    let report = &ready.state.report;
    let (files, functions) = (ready.state.files.len(), ready.functions.docs.len());
    let bytes = app.engine().index_bytes();
    let skipped: Vec<(Skipped, usize, &str)> =
        ready.state.skipped.iter().filter_map(|(why, l)| Some((*why, l.len(), l.first()?.as_str()))).collect();
    if as_json {
        println!(
            "{}",
            json!({"files": files, "functions": functions, "lines": lines, "read": report.read,
                   "seconds": report.seconds, "bytes": bytes, "unsaved": report.unsaved,
                   "scripts_only": ready.state.pages(), "skipped": skipped, "not_read": ready.state.unread()})
        );
    } else {
        println!(
            "{}, {}, {}; {} read in {:.1} s; index of {:.1} MB",
            many(files as i64, "file", "files"),
            many(lines as i64, "line", "lines"),
            many(functions as i64, "function", "functions"),
            report.read,
            report.seconds,
            bytes as f64 / 1e6
        );
        if ready.state.pages() > 0 {
            println!("{} of these files are pages: their scripts are read, not their templates", ready.state.pages());
        }
        print!("{}", not_read(&ready.state.unread().into()));
        for (why, count, first) in &skipped {
            println!("not read, {}: {count} ({first}{})", why.word(), if *count > 1 { ", ..." } else { "" });
        }
        if report.unsaved {
            println!("the index could not be written in {}: everything is read again each time", app.engine().cache().display());
        }
    }
}

/// One line each, for an agent that opens what it wants to judge.
pub fn list(answer: &Value) -> String {
    let lines: Vec<&str> = answer["list"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let total = answer["total"].as_u64().unwrap_or(0);
    let last = lines.last().and_then(|l| l.split(' ').next()?.parse::<u64>().ok());
    let end = match last {
        Some(last) if last < total => format!("{last} of {total}: `--skip {last}` gives the next ones."),
        Some(_) => format!("That is all: {total}."),
        None => format!("Nothing more: the list has {total}."),
    };
    let note = answer["note"].as_str().map_or(String::new(), |n| format!("{n}\n")) + &not_read(&answer["not_read"]);
    format!("{}\n\n{}\n\n{end}\n{note}", answer["how"].as_str().unwrap_or(""), lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `sci fix --apply` writes only the sure ones in a language that needs
    /// `--check`: the line at the end says the safe form when any is unsure.
    #[test]
    fn an_unsure_correction_is_written_with_a_check() {
        let answer = |unsure: bool| {
            let mut f = json!({"places": ["a.rs:1 fix_it"], "how": "fix_it holds what 2 places repeat", "removes": 4, "diff": "", "left": [], "comments": []});
            if unsure {
                f["unsure"] = "rust".into();
            }
            json!({"fixes": [f], "questions": [], "held": [], "refused": [], "applied": false, "removed": 4})
        };
        let said = super::fix(&answer(true));
        assert!(said.contains("`sci fix --apply --check \"<your tests>\"` writes them"), "{said}");
        let said = super::fix(&answer(false));
        assert!(said.contains("`sci fix --apply` writes them") && !said.contains("--check"), "{said}");
    }

    /// More chained on these is possible only once this run wrote one.
    #[test]
    fn more_since_these_are_written_needs_a_correction_written() {
        let answer = |fixes: usize| {
            let mut a = json!({"fixes": [], "questions": [], "held": [], "refused": [], "applied": true, "removed": 0, "next": 1});
            for _ in 0..fixes {
                a["fixes"].as_array_mut().unwrap().push(json!({"places": ["a.mjs:1 f"], "how": "f moves", "removes": 1, "diff": "", "left": [], "comments": []}));
            }
            super::fix(&a)
        };
        assert!(!answer(0).contains("since these are written"), "{}", answer(0));
        assert!(answer(1).contains("# 1 more is possible since these are written"), "{}", answer(1));
    }

    /// Nothing sure points to the list: with its number when it is known,
    /// without it when it is not, and plainly nothing when the list is empty.
    #[test]
    fn nothing_sure_points_to_the_list() {
        let answer = |may: Option<u64>| {
            let mut a = json!({"about": "A", "found": [], "searched": {"files": 3}});
            if let Some(n) = may {
                a["may_slow"] = n.into();
            }
            super::slow(&a)
        };
        assert!(answer(Some(2)).contains("nothing sure in 3 files outside tests; 2 functions may be slow, for an agent to open and sort: sci slow --list"), "{}", answer(Some(2)));
        assert!(answer(Some(1)).contains("nothing sure in 3 files outside tests; 1 function may be slow, for an agent to open and sort: sci slow --list"), "{}", answer(Some(1)));
        assert!(answer(None).contains("nothing sure in 3 files outside tests; what may be slow, for an agent to sort: sci slow --list"), "{}", answer(None));
        assert!(answer(Some(0)).contains("nothing in 3 files outside tests"), "{}", answer(Some(0)));
    }

    /// One file, one unit, one statement and one table are said in the singular.
    #[test]
    fn one_is_said_in_the_singular() {
        let said = super::slow(&json!({"found": [], "may_slow": 0, "searched": {"files": 1}}));
        assert!(said.contains("nothing in 1 file outside tests"), "{said}");
        let said = super::ran(&json!({"run": {"end": "with code 0", "statements": 1, "units": 1, "more": {"copied": 1, "reached": 0, "tables": ["o"]}}, "found": []}));
        assert!(said.contains("1 statement in 1 unit"), "{said}");
        assert!(said.contains("rows of 1 table: 1 row added"), "{said}");
    }

    /// An entry is never said to be part of itself; held by a longer one, the
    /// lines of the holder are said.
    #[test]
    fn a_part_is_not_said_of_itself() {
        let answer = |part_of: Value| {
            json!({
                "families": [{"chance": 0.64, "count": 2, "statements": 9, "kind": "renamed",
                    "places": [{"path": "s.py", "name": "helper", "lines": [2, 6]}, {"path": "t.py", "name": "helper", "lines": [2, 6]}],
                    "also": [], "part": true, "part_of": part_of, "why": "same code"}],
                "data": [], "data_total": 0, "data_left_out": 0, "total": 1, "saved": 9, "left_out": 0,
                "searched": {"functions": 2, "files": 2}
            })
        };
        let said = super::text(crate::Tool::Duplicates, &answer(json!({"path": "s.py", "name": "helper", "lines": [2, 6]})));
        assert!(!said.contains("part of s.py"), "{said}");
        let said = super::text(crate::Tool::Duplicates, &answer(json!({"path": "s.py", "name": "helper", "lines": [2, 10]})));
        assert!(said.contains("part of s.py:2-10  helper"), "{said}");
    }

    /// Nothing shown, and less sure things held back: the count is said.
    #[test]
    fn nothing_shown_says_how_many_are_less_sure() {
        let said = |less_sure: u64| super::text(crate::Tool::Audit, &json!({"problems": [], "total": 0, "lines": 0, "less_sure": less_sure, "searched": {"files": 80}}));
        assert!(said(113).contains("Nothing worth your time here: 80 files read, 113 less sure: --all"), "{}", said(113));
        assert!(said(0).contains("Nothing worth your time here: 80 files read.") && !said(0).contains("less sure: --all"), "{}", said(0));
    }
}
