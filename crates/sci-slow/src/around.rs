//! Slow work outside of code: programs that a script starts, builds that CI
//! runs again, scripts that hold a page back. Read line by line.
use crate::whole::list::{cut, Entry};
use std::collections::BTreeMap;

/// The languages read here line by line, by the names their files are counted under.
pub const READ: [&str; 2] = ["Shell", "Razor"];

/// Would this file say something?
pub fn reads(path: &str) -> bool {
    script(path) || flow(path) || page(path)
}

fn script(path: &str) -> bool {
    [".sh", ".bash", ".zsh"].iter().any(|e| path.ends_with(e))
}

fn flow(path: &str) -> bool {
    (path.ends_with(".yml") || path.ends_with(".yaml")) && (path.contains(".github/workflows/") || path.ends_with(".gitlab-ci.yml"))
}

fn page(path: &str) -> bool {
    [".html", ".erb", ".ejs", ".hbs", ".blade.php", ".twig", ".jinja", ".j2", ".cshtml"].iter().any(|e| path.ends_with(e))
}

pub fn read(path: &str, text: &str) -> Vec<Entry> {
    if script(path) {
        shell(path, text)
    } else if flow(path) {
        jobs(path, text)
    } else {
        held(path, text).into_iter().collect()
    }
}

/// Programs that take long to start, or that ask far away.
const HEAVY: &[&str] = &["python", "python3", "node", "bun", "npx", "npm", "pnpm", "yarn", "deno", "ruby", "perl", "php", "java", "curl", "wget", "git", "gh", "docker", "kubectl", "find", "jq", "cargo", "go", "make"];
/// Quick, but not once a line.
const LIGHT: &[&str] = &["grep", "sed", "awk", "cut", "tr", "basename", "dirname", "cat", "date", "stat", "head", "tail", "sort", "wc", "file"];

/// The programs that a line starts, by where their names stand.
fn starts(line: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut head = true;
    for word in line.replace("$(", " ( ").replace('`', " ( ").replace("&&", " & ").replace("||", " | ").replace(';', " ; ").split_whitespace() {
        let bare = word.trim_matches(['"', '\'']);
        if head {
            let name = bare.rsplit('/').next().unwrap_or(bare);
            if let Some(p) = HEAVY.iter().chain(LIGHT).find(|p| **p == name) {
                out.push(*p);
            }
        }
        // `if ! VAR=x timeout 5 git …`
        head = matches!(bare, "(" | "&" | "|" | ";" | "then" | "do" | "else" | "if" | "elif" | "while" | "until" | "!" | "exec" | "time" | "sudo" | "nohup" | "{" | "env") || head && (bare.contains('=') || bare == "timeout" || bare.parse::<f64>().is_ok() || bare.ends_with('s') && bare.trim_end_matches('s').parse::<f64>().is_ok());
        head |= word.ends_with("=(") || word.ends_with('(');
    }
    out
}

/// The name of the function that a line of a script begins, and what follows it there: `warn() {`, `function warn {`.
fn opens(line: &str) -> Option<(&str, &str)> {
    if line.starts_with([' ', '\t']) {
        return None;
    }
    let said = line.strip_prefix("function ").map(str::trim_start);
    let of = said.unwrap_or(line);
    let end = of.find(|c: char| !(c.is_alphanumeric() || "_-:.".contains(c))).unwrap_or(of.len());
    let (name, rest) = of.split_at(end);
    let rest = rest.trim();
    let body = rest.strip_prefix('(').map(str::trim_start).and_then(|r| r.strip_prefix(')')).map(str::trim_start);
    let body = body.or_else(|| said.map(|_| rest))?;
    (!name.is_empty() && (body.is_empty() || body.starts_with(['{', '(', '#']))).then_some((name, body))
}

/// Whether what a line opens is closed there, its texts and its comment left out.
fn balanced(body: &str) -> bool {
    let (mut deep, mut quote, mut before) = (0, None, ' ');
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => drop(chars.next()),
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '\\' => drop(chars.next()),
                '#' if before.is_whitespace() => break,
                '{' | '(' => deep += 1,
                '}' | ')' => deep -= 1,
                _ => {}
            },
        }
        before = c;
    }
    deep <= 0 && quote.is_none()
}

fn shell(path: &str, text: &str) -> Vec<Entry> {
    struct Part {
        name: String,
        from: u32,
        to: u32,
        seen: BTreeMap<(bool, &'static str), usize>,
    }
    let mut parts: Vec<Part> = Vec::new();
    let (mut inside, mut loops, mut quoted) = (None::<char>, 0i32, None::<String>);
    // Where the loop that holds the others starts.
    let mut looped = 0;
    for (n, line) in text.lines().enumerate() {
        let (n, bare) = (n as u32 + 1, line.trim());
        // A text for another program is not run here.
        if let Some(end) = &quoted {
            if bare == end {
                quoted = None;
            }
            continue;
        }
        if bare.starts_with('#') {
            continue;
        }
        if let Some((_, end)) = line.split_once("<<").filter(|x| !x.1.starts_with('<')) {
            let word: String = end.trim_start_matches(['-', ' ']).trim_start_matches(['"', '\'']).chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            quoted = (!word.is_empty()).then_some(word);
        }
        let mut alone = false;
        if let Some((name, body)) = opens(line) {
            // `warn() { echo "$1"; }`: its lines end here, and what follows is not its own.
            let close = if body.starts_with('(') { ')' } else { '}' };
            alone = !body.is_empty() && !body.starts_with('#') && balanced(body);
            inside = Some(close);
            parts.push(Part { name: name.to_owned(), from: n, to: n, seen: BTreeMap::new() });
        }
        let first = bare.split_whitespace().next().unwrap_or("");
        if matches!(first, "for" | "while" | "until") {
            looped = if loops == 0 { n } else { looped };
            loops += 1;
        }
        let found = starts(bare);
        if inside.is_none() && !found.is_empty() && parts.last().is_none_or(|p| !p.name.is_empty() || n > p.to + 15 || n > p.from + 60) {
            parts.push(Part { name: String::new(), from: if loops > 0 { looped } else { n }, to: n, seen: BTreeMap::new() });
        }
        if let Some(p) = parts.last_mut().filter(|_| inside.is_some() || !found.is_empty()) {
            p.to = n;
            for f in found {
                *p.seen.entry((loops > 0, f)).or_default() += 1;
            }
        }
        if first == "done" || bare.ends_with("; done") {
            loops = (loops - 1).max(0);
            // The loop is a part of what it holds, to its end.
            if let Some(p) = parts.last_mut().filter(|p| loops == 0 && p.to >= looped) {
                p.to = n;
            }
        }
        if alone || inside.is_some_and(|close| line.starts_with(close)) {
            (inside, loops) = (None, 0);
        }
    }
    // Run at each prompt, at each event, or by hand.
    let low = path.to_ascii_lowercase();
    let often = ["hook", "status", "prompt", "watch", "guard"].iter().any(|w| low.contains(w));
    let start = if often { "script, often by its name" } else { "script" };
    parts.into_iter().filter_map(|p| {
        let mut seen: Vec<(f64, String)> = p.seen.iter().filter(|((looped, f), n)| *looped || HEAVY.contains(f) && **n > 0).map(|((looped, f), n)| {
            let ms = if HEAVY.contains(f) { 20.0 } else { 2.0 } * *n as f64 * if *looped { 25.0 } else { 1.0 };
            (ms, format!("starts {f}{}{}", if *n > 1 { format!(" ×{n}") } else { String::new() }, if *looped { " in a loop" } else { "" }))
        }).collect();
        seen.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let ms: f64 = seen.iter().map(|s| s.0).sum();
        (!seen.is_empty()).then(|| Entry { path: path.into(), lines: (p.from, p.to), name: p.name, start: start.into(), why: seen.into_iter().map(|s| s.1).collect(), rate: if often { 0.1 } else { 0.003 }, kinds: [("script", ms)].into(), ..Entry::default() })
    }).collect()
}

/// Commands of CI that take minutes.
fn long(command: &str) -> bool {
    let words: Vec<&str> = command.split(|c: char| !c.is_alphanumeric() && c != '-').collect();
    words.iter().any(|w| matches!(*w, "build" | "test" | "verify" | "install" | "ci" | "compile" | "package" | "pytest" | "check" | "bench" | "make" | "e2e" | "lint" | "clippy")) && command.len() > 6
}

fn jobs(path: &str, text: &str) -> Vec<Entry> {
    struct Job {
        name: String,
        from: u32,
        to: u32,
        runs: Vec<String>,
        kept: bool,
        times: bool,
    }
    let mut all: Vec<Job> = Vec::new();
    let (mut within, mut block) = (false, None::<usize>);
    for (n, line) in text.lines().enumerate() {
        let (n, deep, bare) = (n as u32 + 1, line.len() - line.trim_start().len(), line.trim());
        if bare.is_empty() || bare.starts_with('#') {
            continue;
        }
        if deep == 0 {
            within = bare == "jobs:" || path.ends_with(".gitlab-ci.yml");
        }
        if within && (deep == 2 && bare.ends_with(':') || deep == 0 && path.ends_with(".gitlab-ci.yml") && bare.ends_with(':')) {
            all.push(Job { name: bare.trim_end_matches(':').into(), from: n, to: n, runs: Vec::new(), kept: false, times: false });
            block = None;
            continue;
        }
        let Some(job) = all.last_mut().filter(|_| within) else { continue };
        job.to = n;
        job.kept |= bare.contains("cache");
        job.times |= bare.starts_with("matrix:");
        let step = bare.trim_start_matches("- ");
        if block.is_some_and(|b| deep <= b) {
            block = None;
        }
        let command = match step.strip_prefix("run:").or_else(|| step.strip_prefix("script:")).map(str::trim) {
            Some("|" | ">" | "|-" | ">-" | "") => {
                block = Some(deep);
                continue;
            }
            Some(c) => c,
            None if block.is_some() => bare,
            None => continue,
        };
        if long(command) {
            job.runs.push(cut(command.trim_start_matches("- "), 44));
        }
    }
    let of: Vec<(String, Vec<String>)> = all.iter().map(|j| (j.name.clone(), j.runs.clone())).collect();
    all.into_iter().filter(|j| !j.runs.is_empty()).map(|j| {
        let (mut why, mut ms) = (Vec::new(), 10_000.0);
        let mut seen: Vec<&String> = Vec::new();
        for r in &j.runs {
            if seen.contains(&r) {
                continue;
            }
            seen.push(r);
            let times = j.runs.iter().filter(|x| *x == r).count();
            // The name of the program and of what it does, whatever follows.
            let same = |x: &String| x.split_whitespace().take(3).eq(r.split_whitespace().take(3));
            let others: Vec<&str> = of.iter().filter(|o| o.0 != j.name && o.1.iter().any(same)).map(|o| o.0.as_str()).collect();
            let again = if times > 1 { format!(" ×{times}") } else if others.is_empty() { String::new() } else { format!(", also in job {}", cut(&others.join(", "), 30)) };
            ms += if again.is_empty() { 0.0 } else { 20_000.0 };
            why.push(format!("runs {r}{again}"));
        }
        if !j.kept {
            why.push("keeps no cache".into());
            ms += 10_000.0;
        }
        Entry { path: path.into(), lines: (j.from, j.to), name: j.name, start: if j.times { "CI, for each of a matrix" } else { "CI" }.into(), why, rate: 0.003, kinds: [("CI", ms)].into(), ..Entry::default() }
    }).collect()
}

/// What makes a page wait: scripts and styles from elsewhere, data written in it.
fn held(path: &str, text: &str) -> Option<Entry> {
    let (mut scripts, mut data, mut images) = (Vec::new(), 0, 0);
    let (mut asks, mut loops) = (0, 0i32);
    let (mut from, mut to) = (u32::MAX, 0);
    for (n, line) in text.lines().enumerate() {
        let n = n as u32 + 1;
        let mut here = false;
        for tag in line.split("<script").skip(1) {
            let tag = tag.split('>').next().unwrap_or(tag);
            if let Some(src) = tag.split_once("src=").map(|s| s.1.trim_start_matches(['"', '\''])).filter(|_| !["defer", "async", "module"].iter().any(|w| tag.contains(w))) {
                let name = src.split(['"', '\'', '?', ' ']).next().unwrap_or("");
                scripts.push(cut(name.rsplit('/').next().unwrap_or(name), 24));
                here = true;
            }
        }
        if line.contains("to_json") || line.contains("@json(") || line.contains("|tojson") || line.contains("| tojson") || line.contains("json_encode(") || line.contains("JsonSerializer.Serialize") {
            data += 1;
            here = true;
        }
        // `<% groups.each do |g| %> … Permission.find_by(…)`
        loops += (line.contains("each do") || line.contains("@foreach") || line.contains(".map do")) as i32;
        if (path.ends_with(".erb") || path.ends_with(".php")) && [".find_by(", ".where(", ".exists?", ".count %>", ".includes?(", "::find(", "::where(", "->get()", "->count()", ".find("].iter().any(|w| line.contains(w)) {
            asks += if loops > 0 { 10 } else { 1 };
            here = true;
        }
        loops = (loops - line.contains("@endforeach") as i32).max(0);
        if line.contains("<img") && !line.contains("lazy") {
            images += 1;
            here = true;
        }
        if here {
            from = from.min(n);
            to = n;
        }
    }
    let mut why = Vec::new();
    if !scripts.is_empty() {
        why.push(format!("{} script{} {} the page back: {}", scripts.len(), if scripts.len() == 1 { "" } else { "s" }, if scripts.len() == 1 { "holds" } else { "hold" }, cut(&scripts.join(", "), 90)));
    }
    if data > 0 {
        why.push(format!("writes data as JSON in the page{}", if data > 1 { format!(" ×{data}") } else { String::new() }));
    }
    if asks > 0 {
        why.push(format!("queries written in the page: {}{}", asks / 10 + asks % 10, if asks > 9 { ", in a loop" } else { "" }));
    }
    if images > 2 {
        why.push(format!("{images} images loaded at once"));
    }
    // Milliseconds of a visit, to one digit.
    let ms = (scripts.len() + data) as f64 * 50.0 + images as f64 * 5.0 + f64::from(asks) * 5.0;
    (!why.is_empty()).then(|| Entry { path: path.into(), lines: (from, to), name: String::new(), start: "page".into(), why, rate: 0.02, kinds: [("page", ms)].into(), ..Entry::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(path: &str, text: &str) -> Vec<String> {
        read(path, text).iter().map(|e| format!("{}:{}-{} {} {}", e.path, e.lines.0, e.lines.1, e.name, e.why.join("; "))).collect()
    }

    #[test]
    fn a_script_says_what_it_starts() {
        let text = "#!/bin/sh\nhuman() {\n  T=$(python3 -c 'x')\n  python3 -m y | head\n}\nfor f in *; do\n  if ! grep -q x \"$f\"; then git add \"$f\"; fi\ndone\n# git status\necho git\n";
        assert_eq!(said("status.sh", text), ["status.sh:2-5 human starts python3 ×2", "status.sh:6-8  starts git in a loop; starts grep in a loop"]);
        // A function of one line ends there, whatever stands in its texts.
        for warn in ["warn() { echo \"$1\"; }", "warn () { echo '}{' \"{\"; } # }", "function warn { echo x; }", "warn() ( echo x )", "warn() { echo x; };", "warn()\n{\n  echo x\n}", "warn() { # says it\n  echo x\n}", "warn() (\n  echo x\n)"] {
            let top = warn.lines().count() + 2;
            let text = format!("{warn}\n\nfor f in *.txt; do\n  grep -q x \"$f\" && warn \"$f\"\ndone\n\nfor f in *.md; do\n  grep -q y \"$f\"\ndone\n");
            assert_eq!(said("a.sh", &text), [format!("a.sh:{top}-{}  starts grep ×2 in a loop", top + 6)], "{warn}");
        }
        assert_eq!(said("a.sh", "all() { for f in *; do git add \"$f\"; done; }\ngit push\n"), ["a.sh:1-1 all starts git", "a.sh:2-2  starts git"]);
    }

    #[test]
    fn a_job_says_what_another_runs_too() {
        let text = "on: push\njobs:\n  a:\n    steps:\n      - run: mvn clean verify\n  b:\n    steps:\n      - uses: actions/cache@v4\n      - run: |\n          echo hello\n          mvn clean verify -o\n";
        assert_eq!(said(".github/workflows/x.yml", text), [".github/workflows/x.yml:3-5 a runs mvn clean verify, also in job b; keeps no cache", ".github/workflows/x.yml:6-11 b runs mvn clean verify -o, also in job a"]);
    }

    #[test]
    fn a_page_says_what_it_waits_for() {
        let text = "<head>\n<script src=\"https://x/chart.js?v=1\"></script>\n<script defer src=\"/a.js\"></script>\n</head>\n<div data-rows=\"<%= rows.to_json %>\">\n";
        assert_eq!(said("a.html.erb", text), ["a.html.erb:2-5  1 script holds the page back: chart.js; writes data as JSON in the page"]);
        assert!(read("b.html", "<p>").is_empty());
    }
}
