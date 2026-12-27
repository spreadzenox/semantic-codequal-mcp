//! The same answers, for people.
use sci_app::{App, Ready, Tool};
use sci_engine::files::Skipped;
use serde_json::{json, Value};
use std::fmt::Write;

fn place(v: &Value) -> String {
    let name = v["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("(no name)");
    format!("{}:{}  {name}", v["path"].as_str().unwrap_or(""), v["lines"][0])
}

/// How alike the copies of a family are.
fn alike(kind: &str) -> &'static str {
    match kind {
        "file" => "whole files",
        "exact" => "identical",
        "renamed" => "only names or constants differ",
        "shape" => "same structure, other calls",
        "region" => "part of longer functions",
        _ => "a few statements differ",
    }
}

fn several(count: &Value, what: &str) -> String {
    format!("{count} {what}{}", if count.as_u64() == Some(1) { "" } else { "s" })
}

fn sure(v: &Value) -> String {
    match v["chance"].as_f64() {
        Some(chance) => format!("{:3.0} %", chance * 100.0),
        None => "     ".into(),
    }
}

pub fn slow(answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let found = answer["found"].as_array().unwrap_or(&none);
    for f in found {
        let part = |key: &str| f[key].as_str().unwrap_or("");
        out.push_str(&format!("{}:{}  {}\n       {}\n", part("path"), f["line"], part("in"), part("why")));
        for more in ["checked", "provided"].map(part).iter().filter(|t| !t.is_empty()) {
            out.push_str(&format!("       {more}\n"));
        }
        out.push('\n');
    }
    let files = &answer["searched"]["files"];
    out + &match found.len() {
        0 => format!("nothing sure in {files} files\n"),
        1 => format!("1 place to look at in {files} files\n"),
        n => format!("{n} places to look at in {files} files\n"),
    }
}

/// The diffs, that `patch -p1` or `git apply` reads, and the rest as comments.
pub fn fix(answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let list = |key: &str| answer[key].as_array().unwrap_or(&none);
    let words = |of: &Value| of.as_array().unwrap_or(&none).iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let held = list("held").iter().map(|f| (f, true));
    for (f, shown) in list("fixes").iter().map(|f| (f, answer["applied"] == false)).chain(held) {
        out.push_str(&format!("# {}\n", words(&f["places"]).join("\n# ")));
        out.push_str(&format!("# {}, {} lines less\n", f["how"].as_str().unwrap_or(""), f["removes"]));
        for left in words(&f["left"]) {
            out.push_str(&format!("# left as it is: {left}\n"));
        }
        if shown {
            out.push_str(f["diff"].as_str().unwrap_or(""));
        }
        out.push('\n');
    }
    for f in list("undone") {
        out.push_str(&format!("# {}\n# taken back, your command fails with it: {}\n\n", words(&f["places"]).join("\n# "), f["said"].as_str().unwrap_or("")));
    }
    let done = if answer["checked"] == true { "written, each accepted by your command: read `git diff`" } else if answer["applied"] == true { "written: run your tests, then read `git diff`" } else { "proposed: `sci fix --apply` writes them" };
    if !list("held").is_empty() {
        out.push_str(&format!("# {} corrections shown and not written. {}\n", list("held").len(), answer["held_why"].as_str().unwrap_or("")));
    }
    out.push_str(&format!("# {} corrections {done}; {} lines less; {} families without a sure correction (--json says why)\n", list("fixes").len(), answer["removed"], list("refused").len()));
    out
}

pub fn text(tool: Tool, answer: &Value) -> String {
    let mut out = String::new();
    let none = Vec::new();
    let list = |key: &str| answer[key].as_array().unwrap_or(&none);
    let mut line = |text: String| writeln!(out, "{text}").expect("writing to a string");
    match tool {
        Tool::Find => {
            if let Some(about) = answer["about"].as_str() {
                line(about.into());
            }
            line(answer["advice"].as_str().unwrap_or("").into());
            for found in list("found") {
                line(format!("\n{}  {}", sure(found), place(found)));
                if let Some(why) = found["why"].as_str() {
                    line(format!("       {why}"));
                }
            }
            if let Some(source) = list("found").first().and_then(|f| f["source"].as_str()) {
                line(format!("\n{source}"));
            }
            if !list("parts").is_empty() {
                line("\nmay do a part of it:".into());
            }
            for part in list("parts") {
                line(format!("{}  {}", sure(part), place(part)));
            }
            // One chance in twenty is a guess: worth a line only when there is nothing else.
            let least = if list("found").is_empty() { 0.0 } else { 0.05 };
            let known: Vec<&Value> = list("libraries").iter().filter(|f| f["chance"].as_f64().unwrap_or(0.0) >= least).collect();
            if !known.is_empty() {
                line("\nfrom libraries:".into());
            }
            for f in known {
                let (name, about) = (f["name"].as_str(), f["about"].as_str());
                line(format!("{}  {}  {}", sure(f), name.unwrap_or(""), about.unwrap_or("")));
            }
        }
        Tool::Check => {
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
                if let Some(diff) = alert["correction"]["diff"].as_str() {
                    line(diff.into());
                }
            }
            for file in list("unread") {
                line(format!("not read in full: {}", file["path"].as_str().unwrap_or("")));
            }
            line(format!(
                "{} in {}: {} to look at, {} more in tests (--json)",
                several(&answer["checked"]["functions"], "new or changed function"),
                several(&answer["checked"]["files"], "file"),
                list("alerts").len(),
                list("tests").len()
            ));
        }
        Tool::Callers => {
            for f in list("found") {
                let count = f["count"].as_u64().unwrap_or(0);
                line(format!(
                    "{}:{}  {}  ({count} call{})",
                    f["path"].as_str().unwrap_or(""),
                    f["line"],
                    f["name"].as_str().unwrap_or(""),
                    if count == 1 { "" } else { "s" }
                ));
                let callers = f["callers"].as_array().unwrap_or(&none);
                for c in callers {
                    line(format!(
                        "  {} {}:{}  {}",
                        if c["sure"] == false { "?" } else { " " },
                        c["path"].as_str().unwrap_or(""),
                        c["line"],
                        c["in"].as_str().unwrap_or("")
                    ));
                }
                if count as usize > callers.len() {
                    line(format!("    and {} more", count as usize - callers.len()));
                }
                line(String::new());
            }
            line(format!("{} of that name; ? marks a likely call", answer["total"]));
        }
        Tool::Duplicates => {
            if !list("families").is_empty() {
                line("Chance that the copies are worth merging, then where they are; the surest first.\n".into());
            }
            for f in list("families") {
                line(format!(
                    "{}  {} copies of {}: {}",
                    sure(f),
                    f["count"],
                    several(&f["statements"], "statement"),
                    alike(f["kind"].as_str().unwrap_or(""))
                ));
                let places = f["places"].as_array().unwrap_or(&none);
                for p in places {
                    line(format!("       {}", place(p)));
                }
                let more = f["count"].as_u64().unwrap_or(0) as usize - places.len();
                if more > 0 {
                    line(format!("       and {more} more"));
                }
                if let Some(why) = f["why"].as_str() {
                    line(format!("       {why}"));
                }
                line(String::new());
            }
            let (shown, total) = (list("families").len() as u64, answer["total"].as_u64().unwrap_or(0));
            let mut end = match total {
                0 => format!("Nothing worth merging in {}.", several(&answer["searched"]["functions"], "function")),
                _ => format!("{} to merge, {shown} shown; about {} to remove.", several(&answer["total"], "place"), several(&answer["saved"], "statement")),
            };
            if shown < total {
                end += &format!(" `--limit {}` shows more.", total.min(200));
            }
            match answer["left_out"].as_u64().unwrap_or(0) {
                0 => {}
                n => end += &format!(" Seldom worth it, shown by `--all`: {n}."),
            }
            line(end);
        }
    }
    out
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
                   "skipped": skipped})
        );
    } else {
        println!(
            "{files} files, {lines} lines, {functions} functions; {} read in {:.1} s; index of {:.1} MB",
            report.read,
            report.seconds,
            bytes as f64 / 1e6
        );
        for (why, count, first) in &skipped {
            println!("not read, {}: {count} ({first}{})", show_why(*why), if *count > 1 { ", ..." } else { "" });
        }
        if report.unsaved {
            println!("the index could not be written in {}: everything is read again each time", app.engine().cache().display());
        }
    }
}

fn show_why(why: Skipped) -> &'static str {
    match why {
        Skipped::Vendored => "other people's code",
        Skipped::Generated => "written by a tool",
        Skipped::TooLarge => "too large",
        Skipped::NotText => "not code",
        Skipped::Gone => "listed by git, not there",
        Skipped::NotAFile => "links and pipes",
        Skipped::Unreadable => "refused by the system",
        Skipped::Failed => "sci failed on it, please report it",
    }
}
