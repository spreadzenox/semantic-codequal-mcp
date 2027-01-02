//! `sci hook`: called by the agent's own client, so that what exists is seen
//! without being looked for.
//!
//! - When a session starts: the project is read, behind everything else.
//! - When a request arrives: a short list of functions that may do a part of it.
//! - When the agent is about to stop: see [`crate::turn`].
//! - Before a write that holds the same code as the project: the write is refused
//!   once, with the function to call and its code. The same write sent again goes through.
use crate::instead::{self, Held, Texts};
use crate::loading::Reach;
use crate::{antigravity, turn};
use sci_app::libraries::said;
use sci_app::{read_behind, wide, App, ALERT};
use sci_find::{terms, way};
use sci_engine::helpers::{Ask, Helper};
use sci_dup::is_test;
use sci_dup::record::What;
use sci_engine::reuse::{asks_for_tests, names, Candidate, Written, WORTH};
use sci_engine::Functions;
use sci_engine::twins::SYSTEMS;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A request is answered when its best function reaches the first, with those
/// that reach the second: a line costs little and nothing is interrupted.
const LISTED: (f32, f32) = (0.08, 0.03);
const LIST: usize = 6;
/// The request may describe a function that exists: the first answers of a search by its words join
/// the list from the first closeness on, and make one alone when the best reaches the second. On
/// 1,000 such requests the function was shown 797 times without them, 838 with.
const ASKED: usize = 2;
const ASKED_CLOSE: (f32, f32) = (0.35, 0.45);
/// The same for functions of libraries.
const LIBRARY_LISTED: f32 = 0.2;
/// Packages never read on this machine are read behind the answer: one alone
/// can take seconds.
const LIBRARY_PATIENCE: Duration = Duration::ZERO;
/// Characters read of a request.
const REQUEST: usize = 4000;

/// How long changed files may hold the answer; the rest is read behind it.
const PATIENCE: Duration = Duration::from_millis(500);
/// The same when the agent is about to stop: no write waits, and what is not read is not said.
const LAST_PATIENCE: Duration = Duration::from_secs(3);
const READING: &str = "sci is still reading this project: this write was not compared with it. Ask check_diff, or `sci check`, once it is done.";
/// After this the client goes on without us, whatever happens.
const LAST: Duration = Duration::from_secs(8);

/// Whose words the call and the answer are in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Client {
    /// Claude Code, Codex, Muse Code and the plugin of opencode.
    Claude,
    Cursor,
    Antigravity,
}

/// Answer the client on standard input. Whatever goes wrong here, the write
/// goes on: some clients take a failing hook for a refusal. `root`: asked for
/// on the command line, else the folder the client works in.
pub fn main(root: Option<PathBuf>, anyway: bool, client: Client) {
    std::thread::spawn(|| {
        std::thread::sleep(LAST);
        std::process::exit(0);
    });
    let answer = std::panic::catch_unwind(move || {
        let mut call = Vec::new();
        std::io::stdin().read_to_end(&mut call).ok()?;
        let call: Value = serde_json::from_str(&String::from_utf8_lossy(&call)).ok()?;
        let there = || call["cwd"].as_str().map(PathBuf::from).filter(|d| d.is_absolute() && d.is_dir());
        let root = root.or_else(there).or_else(|| std::env::current_dir().ok())?;
        if let Some(why) = wide::refused(&root).filter(|_| !anyway) {
            eprintln!("sci: {why}");
            return None;
        }
        let call = match client {
            Client::Antigravity => antigravity::read(&root, &call)?,
            Client::Cursor if call["hook_event_name"] == "stop" => at_the_end(&call)?,
            _ => call,
        };
        if call["hook_event_name"] == "SessionStart" {
            read_behind(&root);
            return None;
        }
        let app = App::open_anyway(&root, None).ok()?.patient(if call["hook_event_name"] == "Stop" { LAST_PATIENCE } else { PATIENCE });
        let mut answer = run(&app, &call, client);
        answer.iter_mut().for_each(|a| app.from_here(a));
        app.finish();
        match client {
            Client::Antigravity => antigravity::answer(&answer?),
            // Cursor takes it as the next message of the user.
            Client::Cursor if call["hook_event_name"] == "Stop" => Some(json!({"followup_message": answer?["reason"]})),
            _ => answer,
        }
    });
    if let Ok(Some(answer)) = answer {
        // The client may be gone.
        let _ = writeln!(std::io::stdout(), "{answer}");
    }
    std::process::exit(0);
}

/// The end of a turn as Cursor says it, in the words of the others; nothing when it was stopped or failed.
fn at_the_end(call: &Value) -> Option<Value> {
    let again = call["loop_count"].as_u64().unwrap_or(0) > 0;
    (call["status"] == "completed").then(|| json!({"hook_event_name": "Stop", "conversation_id": call["conversation_id"], "stop_hook_active": again}))
}

/// The answer for the client, or nothing: a hook that fails must not stop work.
pub fn run(app: &App, call: &Value, client: Client) -> Option<Value> {
    let session = call["session_id"]
        .as_str()
        .or_else(|| call["conversation_id"].as_str())
        .unwrap_or("");
    let mut memory = Memory::open(app, session);
    if let Some(prompt) = call["prompt"].as_str() {
        let mark = kept(app, session, 'm');
        let _ = if moves(prompt) { std::fs::create_dir_all(mark.parent()?).and_then(|()| std::fs::write(&mark, "")) } else { std::fs::remove_file(&mark) };
        return on_request(app, prompt);
    }
    if call["hook_event_name"] == "Stop" {
        return turn::left(app, call, session, &mut memory);
    }
    let files = after(&app.folder(), call.get("tool_input").or_else(|| call.get("input"))?)?;
    let files: Vec<(String, String)> = files.into_iter().filter_map(|(path, text)| Some((app.named(&path).ok()?, text))).collect();
    // For all the files of one write.
    let until = std::cell::OnceCell::new();
    let mut lines: Vec<String> = files.iter().filter_map(|(path, text)| {
        let b = app.engine().breaks(path, text).filter(|_| sci_app::checker::may_be_told(app.engine().root(), path, text, *until.get_or_init(|| std::time::Instant::now() + sci_app::checker::MOST)))?;
        Some(format!("sci: {path} could be read whole before this write and cannot after it, for a fault or a form that sci does not know{}{b}", if b.line.is_some() { format!(": {path}") } else { String::new() }))
    }).collect();
    let ready = app.at_hand();
    // Once a session: silence would be taken for an answer.
    let read = |(path, text): &(String, String)| !text.is_empty() && sci_langs::lang_of(path, text).is_some();
    if ready.is_none() && files.iter().any(read) && memory.told.insert(READING.to_owned()) && memory.save().is_some() {
        lines.push(READING.to_owned());
    }
    // Cursor and Antigravity take no word with a write that goes on: `check` tells them.
    let note = || (!lines.is_empty() && client == Client::Claude).then(|| json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": lines.join("\n")}}));
    turn::before(app, session, ready.as_ref().map(|r| &r.functions), files.iter().map(|f| &*f.0));
    let Some(ready) = ready else { return note() };
    let mut written: Vec<Written> = files
        .iter()
        .flat_map(|(path, text)| {
            app.engine()
                .new_before_writing(&ready.functions, path, text, 2)
        })
        .collect();
    let (mut refusals, mut found) = (Vec::new(), HashMap::<String, Vec<Held>>::new());
    let texts = Texts::default();
    let moving = kept(app, session, 'm').exists();
    let new = |path: &str| files.iter().find(|f| f.0 == path).map(|f| &*f.1);
    for w in &mut written {
        w.candidates.retain(|c| !uncallable(&c.path, &c.name) && (!c.tests_only || is_test(&w.path) || c.same_code()) && !built(&w.path, &c.path) && !settled(app, (&w.path, new(&w.path)), &c.path) && stays(app, &files, &c.path, c.lines) && !ready.functions.mirrored(&w.path, &c.path));
        // Not told yet: if it is still twice when the turn ends, that is said then.
        w.candidates.retain(|c| c.path == w.path || last(&c.name) != last(&w.name) || !moving && !replaced(&ready.functions, &files, &w.path, &c.path));
    }
    let inside = |w: &Written| w.candidates.first().is_some_and(|c| inner(&ready.functions, c));
    written.sort_by_key(inside);
    for w in written {
        // It cannot be called from outside: an order that cannot be followed hides those that can.
        // Kept in memory all the same, so the same write sent again goes through.
        let hidden = !refusals.is_empty() && inside(&w);
        let Some((refusal, holder)) = refusal(app, &texts, &w, &mut memory, refusals.is_empty()) else { continue };
        if hidden {
            continue;
        }
        refusals.push(refusal);
        found.entry(w.path).or_default().push(holder);
    }
    if refusals.is_empty() {
        return note();
    }
    // Not remembered, not refused: the second try must always go through.
    memory.save()?;
    let steps: Vec<String> = files.iter().filter_map(|(path, text)| Some(instead::steps(app, &texts, &ready, path, text, found.get(path)?))).flatten().collect();
    let how = if steps.is_empty() { String::new() } else { format!("{}\n", steps.join("\n")) };
    let held = found.values().flatten().all(Held::held);
    let what = if held { ", where the file you write cannot call it as it stands" } else { ". Call it, or give it the parameter it lacks" };
    let mut reason = format!(
        "Write not applied, once: this project already has this code, or nearly{what}:\n{}\n{how}Then send \
         your write without these functions. Send it unchanged only if the code is being moved, or cannot serve: it goes through then.",
        refusals.join("\n"),
    );
    lines.iter().for_each(|l| reason += &format!("\n{l}"));
    if client == Client::Cursor {
        return Some(json!({
            "permission": "deny",
            "agent_message": reason,
            "user_message": "sci: this code already exists in the project",
        }));
    }
    Some(json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
}

fn on_request(app: &App, prompt: &str) -> Option<Value> {
    let end = prompt
        .char_indices()
        .nth(REQUEST)
        .map_or(prompt.len(), |c| c.0);
    let request = &prompt[..end];
    if request.starts_with('/') || request.split_whitespace().count() < 4 {
        return None;
    }
    let ready = app.at_hand()?;
    let functions = &ready.functions;
    // The file to work on, when the request names one.
    let named = request
        .split(|c: char| c.is_whitespace() || "`'\"(),;".contains(c))
        .map(|w| w.trim_start_matches("./").trim_end_matches(['.', ':']))
        .find_map(|w| functions.files.iter().find(|f| f.0 == w));
    let ask = Ask {
        request,
        path: named.map_or("", |f| &f.0),
        side: None,
    };
    let family = named.map(|f| f.1.lang.family());
    // What the request names is known already, or is what must be written.
    let words: HashSet<&str> = request.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
    // `split` may be a word of the sentence, `split_lines` is a name.
    let named = |name: &str| {
        let name = name.rsplit('.').next().unwrap_or("");
        (name.contains('_') || name.contains(char::is_uppercase)) && words.contains(name)
    };
    let mut found = app.engine().suggest(functions, &ask, LIST, |doc| {
        let (_, outline, function) = functions.get(doc);
        family.is_none_or(|l| outline.lang.family() == l) && !named(&function.name)
    });
    let best = found.iter().map(|h| h.chance).fold(0.0, f32::max);
    let least = if best < LISTED.0 { f32::INFINITY } else { LISTED.1 };
    found.retain(|h| h.chance >= least);
    let asked = app.engine().find(functions, "", request, ASKED);
    let close = if found.is_empty() { ASKED_CLOSE.1 } else { ASKED_CLOSE.0 };
    let mut tests_only: HashSet<(String, (u32, u32))> = HashSet::new();
    if asked.first().is_some_and(|c| c.close >= close) {
        for c in asked.into_iter().filter(|c| c.close >= ASKED_CLOSE.0 && !named(&c.name)) {
            if c.tests_only && !is_test(ask.path) && !asks_for_tests(request) {
                tests_only.insert((c.path.clone(), c.lines));
            }
            if !found.iter().any(|h| h.path == c.path && h.lines == c.lines) {
                found.push(Helper { path: c.path, name: c.name, holder: c.holder, lines: c.lines, chance: 0.0 });
            }
        }
    }
    // Six at most, whatever joins the list.
    found.truncate(LIST);
    let mut lines = Vec::new();
    for h in &found {
        lines.push(line(app, h, tests_only.contains(&(h.path.clone(), h.lines))));
    }
    let known = app.in_libraries(&ready, &ask, "", LIBRARY_LISTED, 3, LIBRARY_PATIENCE);
    let mut parts = Vec::new();
    if !lines.is_empty() {
        parts.push(format!(
            "sci: functions of this project that may already do this request or a part of it. Read the \
             ones that fit and call them rather than writing them again; ignore the others.\n{}",
            lines.join("\n")
        ));
    }
    if !known.is_empty() {
        let known: Vec<String> = known.iter().map(said).collect();
        parts.push(format!("sci: in the libraries this project already has, the same way:\n{}", known.join("\n")));
    }
    (!parts.is_empty()).then(|| {
        json!({"hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": parts.join("\n"),
        }})
    })
}

/// Where it is and how it is declared.
fn line(app: &App, h: &Helper, tests_only: bool) -> String {
    let name = match &h.holder {
        Some(holder) => format!("the function inside `{holder}`"),
        None => format!("`{}`", h.name),
    };
    format!("- {}{}", place(app, &h.path, h.lines, &name), if tests_only { " (tests only)" } else { "" })
}

fn place(app: &App, path: &str, lines: (u32, u32), name: &str) -> String {
    format!("{path}:{} {name}: {}", lines.0, declaration(&app.lines_of(path, lines, 30)))
}

/// Whether nobody can call it instead: it makes an object of its own class, or has no name.
pub fn uncallable(path: &str, name: &str) -> bool {
    let (class, own) = name.rsplit_once(['.', ':']).unwrap_or(("", name));
    let (file, ending) = path.rsplit('/').next().and_then(|f| f.split_once('.')).unwrap_or_default();
    matches!(own, "_" | "__init__" | "__construct" | "constructor" | "init" | "initialize")
        || class.rsplit(['.', ':']).next() == Some(own)
        // A method is named without its class there, and a class as its file.
        || matches!(ending, "cs" | "java") && own == file
}

/// Whether the function at these lines is still there once `files` are written: one that moves is not repeated.
fn stays(app: &App, files: &[(String, String)], path: &str, lines: (u32, u32)) -> bool {
    let Some((_, after)) = files.iter().find(|(p, _)| p == path) else { return true };
    let source = app.lines_of(path, lines, usize::MAX);
    let (source, after): (Vec<&str>, Vec<&str>) = (source.lines().collect(), after.lines().collect());
    !source.is_empty() && after.windows(source.len()).any(|w| w == source)
}

/// A line without the marks that stand before its function: `[[nodiscard]] int f()`, `@Override void f()`.
/// One that holds marks alone is left as it is.
fn unmarked(line: &str) -> &str {
    let mut rest = line;
    loop {
        let mark = if rest.starts_with("#[") || rest.starts_with('[') {
            rest.find('[')
        } else if let Some(name) = rest.strip_prefix('@') {
            Some(1 + name.find(|c: char| !(c.is_alphanumeric() || "_.:".contains(c))).unwrap_or(name.len()))
        } else {
            return rest;
        };
        let mark = mark.unwrap_or(0);
        let mut open = 0;
        let end = rest[mark..].char_indices().find(|(_, c)| {
            open += i32::from("([".contains(*c)) - i32::from(")]".contains(*c));
            open <= 0
        });
        let Some((end, last)) = end else { return line };
        let after = rest[mark + end..].strip_prefix([')', ']']).unwrap_or(&rest[mark + end..]).trim_start();
        // A list, an address: no mark.
        if !after.starts_with(|c: char| c.is_alphanumeric() || "_@[#".contains(c)) || !(last.is_whitespace() || ")]".contains(last)) {
            return line;
        }
        rest = after;
    }
}

/// The words of a function before its body, on one line, marks left out.
fn declaration(source: &str) -> String {
    let mut out = String::new();
    let mut open = 0;
    for line in source.lines().map(|l| unmarked(l.trim())) {
        // A mark may take several lines: `@option(`, then its arguments.
        let mark = out.is_empty() && (open > 0 || line.is_empty() || line.starts_with(['@', '#', '[', '/', '*']));
        if !line.starts_with(['/', '*']) {
            open += line.matches(['(', '[']).count();
            open = open.saturating_sub(line.matches([')', ']']).count());
        }
        if mark {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
        if open == 0 || out.len() > 300 {
            break;
        }
    }
    sci_uast::cut(out.trim_end_matches(['{', ' ']), 201)
}

/// One of the two files is made from the other: `TapbackActions.mjs` beside `tapback-actions.ts`, or a script of `dist/`. An
/// agent that cannot run the build writes both by hand, and nobody calls what a build made.
pub fn built(a: &str, b: &str) -> bool {
    let script = |path: &str| [".js", ".mjs", ".cjs"].iter().any(|end| path.ends_with(end));
    if [a, b].iter().any(|path| script(path) && path.split('/').rev().skip(1).any(|folder| ["dist", "build", "out"].contains(&folder))) {
        return true;
    }
    // `card.js` beside `src/card.js`.
    let whole = |path: &str, source: &str| source.strip_suffix(path).is_some_and(|before| before == "src/" || before.ends_with("/src/"));
    if script(a) && (whole(a, b) || whole(b, a)) {
        return true;
    }
    let read = |path: &str| {
        let (stem, kind) = path.rsplit(['/', '\\']).next()?.rsplit_once('.')?;
        let source = match kind { "ts" | "tsx" | "mts" | "cts" => true, "js" | "mjs" | "cjs" | "jsx" => false, _ => return None };
        Some((stem.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase(), source))
    };
    matches!((read(a), read(b)), (Some(a), Some(b)) if a.0 == b.0 && a.1 != b.1)
}

/// Two copies that are right as they are, whatever their code: a migration that has run is not edited, nor may what it does
/// change with a shared function; and a bundler (Bun, esbuild) writes above each part the file it was made from.
pub fn settled(app: &App, a: (&str, Option<&str>), b: &str) -> bool {
    let read = |path: &str| sci_engine::files::text(&app.engine().root().join(path)).unwrap_or_default();
    let made = |path: &str, source: &str| [".js", ".mjs", ".cjs"].iter().any(|e| path.ends_with(e)) && [".ts", ".tsx", ".mts", ".cts"].iter().any(|e| source.ends_with(e));
    migration(a.0) || migration(b) || made(a.0, b) && marked(&a.1.map_or_else(|| read(a.0), str::to_owned), b) || made(b, a.0) && marked(&read(b), a.0)
}

fn migration(path: &str) -> bool {
    let lower = path.to_lowercase();
    let folders: Vec<&str> = lower.split('/').rev().skip(1).collect();
    folders.contains(&"migrations") || folders.windows(2).any(|two| matches!(two, ["migrate", "db"] | ["versions", "alembic"]))
}

/// Whether a line of the script is `// <path of the source>` and nothing else.
fn marked(script: &str, source: &str) -> bool {
    script.lines().filter_map(|l| l.strip_prefix("// ")).any(|l| {
        let l = l.trim_end().trim_start_matches("../").trim_start_matches("./");
        l == source || source.strip_suffix(l).is_some_and(|before| before.ends_with('/'))
    })
}

/// Alike on purpose: the same function for another system, the opposite operation, the same method
/// of a sibling class. One cannot stand for the other, so nothing is refused for it. Of the `exact` same code,
/// only another system is a reason.
fn twins(path: &str, name: &str, other_path: &str, other: &str, exact: bool) -> bool {
    let words = |text: &str| {
        let mut out = BTreeSet::new();
        terms::words(text, |w| {
            out.insert(w.to_owned());
        });
        out
    };
    // `win32` is read as two words: whole parts of the path count too.
    let system = |path: &str| -> BTreeSet<String> {
        let parts = path.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase);
        parts.chain(words(path)).filter(|w| SYSTEMS.contains(&w.as_str())).collect()
    };
    let (here, there) = (system(path), system(other_path));
    if !here.is_empty() && !there.is_empty() && here.is_disjoint(&there) {
        return true;
    }
    if exact {
        return false;
    }
    let split = |n: &str| n.rsplit_once(['.', ':']).map_or((String::new(), n.to_owned()), |(c, n)| (c.to_owned(), n.to_owned()));
    let ((class, own), (other_class, twin)) = (split(name), split(other));
    if own == twin {
        return !class.is_empty() && !other_class.is_empty() && class != other_class;
    }
    way::inverse(&own, &twin)
}

/// The code that `check` would alert on after the write, when it is the same, or when a new function nearly repeats it
/// (in a test, each case has its own words). What `check` would not alert on is not told: of 27 such refusals two judges
/// found 3 right, and of 50 notes 1. Of 28 tasks where Gemini copied what existed, the same code alone is met in 13, and this in 24.
/// The first comes with its code: with one line for all, Claude called what exists in 18 of 33 hard tasks, not in 41 of 66.
fn refusal(app: &App, texts: &Texts, w: &Written, memory: &mut Memory, first: bool) -> Option<(String, Held)> {
    let c = w.worth(ALERT).filter(|c| (c.same_code() || w.new && !is_test(&w.path)) && c.lines.1 - c.lines.0 + 1 >= WORTH)?;
    if twins(&w.path, &w.name, &c.path, &c.name, c.exact()) || is_test(&w.path) && !is_test(&c.path) || !memory.told.insert(format!("{}:{}", w.path, w.name)) {
        return None;
    }
    let held = Held::new(app, texts, c);
    let name = match &held.reach {
        Some(Reach::Class(class) | Reach::Object { class, .. }) if last(&c.name) == c.name && c.holder.is_none() => format!("`{class}.{}`", c.name),
        _ => match &c.holder {
            Some(holder) => format!("the function inside `{holder}`"),
            None => format!("`{}`", c.name),
        },
    };
    let share = if held.held() { None } else { app.away(&w.path, &c.path, &c.name, c.lines, &app.lines_of(&w.path, w.lines, 30)) }.map_or(String::new(), |away| match away {
        sci_app::explain::Away::Word(why) => format!(" ({why} there: share it first)"),
        _ => " (share it first)".to_owned(),
    });
    let line = format!("- instead of `{}`: {}{share}", w.name, place(app, &c.path, c.lines, &name));
    let mut line = if first { format!("{line}\n```\n{}\n```", app.lines_of(&c.path, c.lines, SHOWN).trim_end()) } else { line };
    if let Some(values) = values(c) {
        line += &format!("\n  they differ only by {values}: a parameter for each");
    }
    if c.proven {
        line += "\n  written otherwise, it gave the same results in all the situations tried";
    }
    let granted = c.compared.as_ref().map_or(&[][..], |c| &c.diff.granted);
    if !granted.is_empty() {
        line += &format!("\n  they are the same only if {}", granted.join(" and if "));
    }
    Some((line, held))
}

/// What a parameter would have to say, when nothing else differs: its value there, then here.
fn values(c: &Candidate) -> Option<String> {
    let swaps = &c.compared.as_ref()?.diff.swaps;
    let told: Vec<String> = swaps.iter().filter(|s| s.what.is_some_and(|w| w != What::Local)).map(|s| format!("{} / {}", shown(&s.b), shown(&s.a))).collect();
    (c.one_but_for_values() && !told.is_empty() && told.len() <= VALUES).then(|| told.join(", "))
}

/// Values listed at most: with more, the two are read faster than their list.
const VALUES: usize = 4;

fn short(text: &str) -> String {
    sci_uast::cut(text.lines().next().unwrap_or(""), 60)
}

/// One side of a difference: nothing, when there is none.
fn shown(text: &str) -> String {
    let text = short(text);
    if text.is_empty() { "nothing".into() } else { text }
}

/// A request that speaks of moving code: what it writes again elsewhere is about to leave its place.
fn moves(request: &str) -> bool {
    const STEMS: [&str; 14] = ["move", "moving", "extract", "split", "refactor", "renam", "relocat", "reorgani", "restructur", "consolidat", "separat", "modulari", "hoist", "dedup"];
    request.to_lowercase().split(|c: char| !c.is_alphabetic()).any(|w| STEMS.iter().any(|s| w.starts_with(s)) && w != "movement")
}

/// The write holds again most of the functions of another file: that file is being replaced, not copied from.
fn replaced(functions: &Functions, files: &[(String, String)], path: &str, other: &str) -> bool {
    let Some((_, outline)) = functions.files.iter().find(|(p, _)| **p == *other) else { return false };
    let now: HashSet<String> = files.iter().filter(|f| f.0 == path).flat_map(|(p, text)| names(p, text)).map(|n| last(&n).to_owned()).collect();
    let all = outline.functions.len();
    all >= 3 && 5 * outline.functions.iter().filter(|f| now.contains(last(&f.name))).count() >= 4 * all
}

/// A function written inside another one.
fn inner(functions: &Functions, c: &Candidate) -> bool {
    let Some((_, outline)) = functions.files.iter().find(|(p, _)| **p == *c.path) else { return false };
    let all = &outline.functions;
    all.iter().filter(|f| (f.start_line, f.end_line) == c.lines).any(|f| all.iter().any(|o| o.start <= f.start && o.end >= f.end && (o.start, o.end) != (f.start, f.end)))
}

fn last(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// Lines of the existing function shown in the refusal.
const SHOWN: usize = 60;

/// Where something is kept of a session.
pub fn kept(app: &App, session: &str, what: char) -> PathBuf {
    let name = session.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' });
    app.engine().cache().join("sessions").join(name.take(80).chain([what]).collect::<String>())
}

/// What was refused in a session.
pub struct Memory {
    file: PathBuf,
    /// Functions written that were refused.
    pub told: BTreeSet<String>,
}

impl Memory {
    fn open(app: &App, session: &str) -> Self {
        let file = kept(app, session, 's');
        let told = std::fs::read_to_string(&file).unwrap_or_default();
        Self {
            told: told.lines().map(str::to_owned).collect(),
            file,
        }
    }

    pub fn save(&self) -> Option<()> {
        std::fs::create_dir_all(self.file.parent()?).ok()?;
        let lines: Vec<&str> = self.told.iter().map(String::as_str).collect();
        std::fs::write(&self.file, lines.join("\n")).ok()
    }
}

/// Path and content of each file once the call is done. `None` when the call is
/// not a write that can be followed.
fn after(root: &Path, input: &Value) -> Option<Vec<(String, String)>> {
    let field = |v: &Value, names: &[&str]| -> Option<String> {
        names.iter().find_map(|n| v[*n].as_str()).map(str::to_owned)
    };
    let patch = [&input["command"], &input["patchText"], &input["patch"]]
        .into_iter()
        .find_map(|p| p.as_str().filter(|p| p.contains("*** Begin Patch")));
    if let Some(patch) = patch {
        return Some(patched(root, patch));
    }
    let file =
        field(input, &["file_path", "filePath", "path"])?;
    let (full, rel) = inside(root, &file)?;
    if let Some(content) = input["content"]
        .as_str()
        .or_else(|| input["contents"].as_str())
    {
        return Some(vec![(rel, content.to_owned())]);
    }
    let mut text = text_of(&full).unwrap_or_default();
    let one = [input.clone()];
    let edits = input["edits"].as_array().map_or(&one[..], Vec::as_slice);
    for edit in edits {
        let from = field(edit, &["old_string", "oldString", "old_str", "find"])?;
        let to = field(edit, &["new_string", "newString", "new_str", "replace"])?;
        let all = ["replace_all", "replaceAll"]
            .iter()
            .any(|n| edit[*n] == true);
        if from.is_empty() {
            text = to;
        } else if !text.contains(&from) {
            // The client will say so itself.
            return None;
        } else if all {
            text = text.replace(&from, &to);
        } else {
            text = text.replacen(&from, &to, 1);
        }
    }
    Some(vec![(rel, text)])
}

/// `None` for what is not a file with text.
fn text_of(path: &Path) -> Option<String> {
    sci_engine::files::text(path).ok()
}

/// Full path of a file, and as seen from the folder one works in.
fn inside(root: &Path, file: &str) -> Option<(PathBuf, String)> {
    let full = root.join(file);
    let rel = match full.strip_prefix(root) {
        Ok(rel) => rel.to_str()?.to_owned(),
        // The client may name the project through a symbolic link.
        Err(_) => {
            let real = full.parent()?.canonicalize().ok()?.join(full.file_name()?);
            real.strip_prefix(root).unwrap_or(&real).to_str()?.to_owned()
        }
    };
    Some((full, rel))
}

/// Files an `apply_patch` text writes; nothing is left of one it deletes or moves. One that does not
/// apply is left out: the client will refuse it itself.
fn patched(root: &Path, patch: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut file: Option<(String, String)> = None;
    // Lines of the current hunk, before and after.
    let (mut old, mut new) = (String::new(), String::new());
    let flush = |file: &mut Option<(String, String)>, old: &mut String, new: &mut String| {
        if old == new {
            // Context alone.
        } else if let Some((_, text)) = file.as_mut() {
            if old.is_empty() {
                text.push_str(new);
            } else if text.contains(old.as_str()) {
                *text = text.replacen(old.as_str(), new, 1);
            } else {
                *file = None;
            }
        }
        old.clear();
        new.clear();
    };
    for line in patch.lines() {
        if let Some(head) = line.strip_prefix("*** ") {
            flush(&mut file, &mut old, &mut new);
            if let Some(to) = head.strip_prefix("Move to: ") {
                if let (Some(f), Some((_, rel))) = (file.as_mut(), inside(root, to.trim())) {
                    out.push((std::mem::replace(&mut f.0, rel), String::new()));
                }
                continue;
            }
            if head.starts_with("End of File") {
                continue;
            }
            out.extend(file.take());
            if let Some(path) = head.strip_prefix("Add File: ") {
                file = inside(root, path.trim()).map(|(_, rel)| (rel, String::new()));
            } else if let Some(path) = head.strip_prefix("Update File: ") {
                file = inside(root, path.trim())
                    .and_then(|(full, rel)| Some((rel, text_of(&full)?)));
            } else if let Some(path) = head.strip_prefix("Delete File: ") {
                file = inside(root, path.trim()).map(|(_, rel)| (rel, String::new()));
            }
        } else if line.starts_with("@@") {
            flush(&mut file, &mut old, &mut new);
        } else {
            let (mark, rest) = line.split_at(line.chars().next().map_or(0, char::len_utf8));
            for (side, other) in [(&mut old, "+"), (&mut new, "-")] {
                if mark != other {
                    side.push_str(rest);
                    side.push('\n');
                }
            }
        }
    }
    flush(&mut file, &mut old, &mut new);
    out.extend(file);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn swift_method_on_the_same_line_as_an_attribute() {
        assert_eq!(declaration("@MainActor func update() {\n    work()\n}"), "func update()");
    }

    #[test]
    fn a_copy_is_refused_once_with_what_to_call() {
        let dir = tempfile::tempdir().unwrap();
        let original = "def merge_ranges(ranges):\n    out = []\n    for start, end in sorted(ranges):\n        if out and start <= out[-1][1]:\n            out[-1] = (out[-1][0], max(end, out[-1][1]))\n        else:\n            out.append((start, end))\n    return out\n";
        fs::write(dir.path().join("ranges.py"), original).unwrap();
        fs::write(dir.path().join("report.py"), "import ranges\n").unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        let copy = original
            .replace("merge_ranges", "collapse")
            .replace("out", "kept");
        let call = |session: &str, new: &str| {
            json!({"session_id": session, "tool_name": "Edit", "tool_input": {
                "file_path": dir.path().join("report.py"),
                "old_string": "import ranges\n", "new_string": new}})
        };
        let early = run(&app, &call("a", &copy), Client::Claude).expect("nobody waits for the first reading, and it is said");
        assert_eq!(early["hookSpecificOutput"]["additionalContext"], READING);
        assert_eq!(run(&app, &call("a", &copy), Client::Claude), None, "once");
        app.ready(|_, _| {}).unwrap();
        let answer = run(&app, &call("a", &copy), Client::Claude).expect("refused");
        let why = answer["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap();
        assert!(why.contains("\n- instead of `collapse`: ranges.py:1 `merge_ranges`: def merge_ranges(ranges):\n"), "{why}");
        assert!(why.contains("max(end"), "the code of the first: {why}");
        assert_eq!(
            run(&app, &call("a", &copy), Client::Claude),
            None,
            "the second try goes through"
        );
        assert!(
            run(&app, &call("b", &copy), Client::Claude).is_some(),
            "another session is told too"
        );
        assert_eq!(
            run(
                &app,
                &call(
                    "a",
                    "import ranges\n\ndef f(x):\n    y = x + 1\n    return y\n"
                ),
                Client::Claude
            ),
            None
        );
        // Close to it is left to `check`, and too short for a note.
        let near = copy.replace("sorted(ranges)", "sorted(ranges, key=first)").replace("max(end, kept[-1][1])", "end");
        assert_eq!(run(&app, &call("c", &near), Client::Claude), None);
        // What a tool writes again is not written by hand.
        let made = format!("# Generated by sync.py from ranges.py. Do not edit.\n{copy}");
        assert_eq!(run(&app, &call("d", &made), Client::Claude), None);
        // Editing the original is not copying it.
        let edit = json!({"session_id": "a", "tool_input": {"file_path": "ranges.py",
            "old_string": "out = []", "new_string": "out = list()"}});
        assert_eq!(run(&app, &edit, Client::Claude), None);
        assert_eq!(
            run(
                &app,
                &json!({"tool_input": {"file_path": "../x.py", "content": copy}}),
                Client::Claude
            ),
            None
        );
        assert_eq!(
            run(&app, &json!({"tool_input": {"command": "ls"}}), Client::Claude),
            None
        );
    }

    #[test]
    fn a_write_with_an_inner_copy_is_refused_once() {
        let dir = tempfile::tempdir().unwrap();
        let original = "def outer(items, limit):\n    if not items:\n        return []\n    def inner(a, b):\n        if abs(len(a) - len(b)) > 3:\n            return 99\n        prev = list(range(len(b) + 1))\n        for i, ca in enumerate(a, 1):\n            cur = [i]\n            for j, cb in enumerate(b, 1):\n                cur.append(min(prev[j] + 1, cur[-1] + 1, prev[j - 1] + (ca != cb)))\n            prev = cur\n        return prev[-1]\n    out = []\n    for item in items:\n        if inner(item, limit) <= 2:\n            out.append(item)\n    return out\n";
        fs::write(dir.path().join("orig.py"), original).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let copy = original.replace("outer", "outer_copy");
        let write = |session: &str, text: &str| run(&app, &json!({"session_id": session, "tool_input": {"file_path": "dup.py", "content": text}}), Client::Claude);
        let said = write("a", &copy).expect("refused");
        let why = said["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.contains("- instead of `outer_copy`: orig.py:1 `outer`:"), "{why}");
        assert_eq!(write("a", &copy), None, "the same write again goes through, inner copy and all");
        assert_eq!(write("a", &copy), None);
        // Another function: judged on its own.
        assert!(write("a", &copy.replace("outer_copy", "outer_again")).is_some(), "another function is refused");
        assert!(write("b", &copy).is_some(), "another session is told too");
    }

    #[test]
    fn a_short_exact_copy_is_refused_whatever_its_name_and_its_file() {
        let spans = "def read_span(text):\n    total = 0\n    digits = ''\n    for mark in text:\n        if mark.isdigit():\n            digits += mark\n        else:\n            total += int(digits) * UNITS[mark]\n            digits = ''\n    return total\n";
        let size = "def human_size(n):\n    names = ['B', 'kB', 'MB']\n    i = 0\n    while n >= 1000 and i < len(names) - 1:\n        n /= 1000\n        i += 1\n    return f'{n:.1f} {names[i]}'\n";
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("app")).unwrap();
        fs::write(dir.path().join("app/utils.py"), format!("UNITS = {{'h': 3600, 'm': 60}}\n\n\n{spans}\n\n{size}")).unwrap();
        let close = "def teardown(self):\n    self.shell.stop()\n    for name in self.names:\n        os.environ.pop(name, None)\n    self.names = []\n    self.shell = None\n    os.chdir(self.home)\n";
        fs::create_dir(dir.path().join("tests")).unwrap();
        fs::write(dir.path().join("tests/test_alias.py"), format!("import os\n\n\n{close}")).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let refused = |path: &str, text: &str| run(&app, &json!({"session_id": path, "tool_input": {"file_path": path, "content": text}}), Client::Claude).is_some();
        assert!(refused("lib/utils.py", spans), "same file name, same name");
        assert!(refused("lib/show.py", &size.replace("human_size", "format_bytes")), "another name");
        assert!(refused("lib/show2.py", size), "same name");
        assert!(refused("lib/close.py", close), "from a test to the program");
        assert!(!refused("tests/test_glob.py", close), "each test file keeps its own");
        assert!(!refused("lib_win32/utils.py", "def two(n):\n    a = n\n    return a\n"));
    }

    #[test]
    fn a_copy_in_the_same_file_is_refused_and_told_at_the_end() {
        let lib = "def normalize_tags(tags):\n    cleaned = []\n    for tag in tags:\n        cleaned.append(tag.strip().lower())\n    out = []\n    for item in cleaned:\n        if not out:\n            out.append([item, item])\n        elif item == out[-1][0]:\n            out[-1][1] = item\n        else:\n            out.append([item, item])\n    return out\n";
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("lib.py"), lib).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let write = |session: &str, text: &str| run(&app, &json!({"session_id": session, "tool_input": {"file_path": "lib.py", "content": text}}), Client::Claude);
        // Changed, renamed, or replaced in its place: one function, still one.
        assert_eq!(write("change", &lib.replace("out = []", "out = list()")), None);
        assert_eq!(write("rename", &lib.replace("normalize_tags", "classify_tags")), None);
        assert_eq!(write("replace", &lib.replace("out[-1][1] = item", "out[-1][1] = item.upper()")), None);
        // The same function again, exact, in its own file: refused, and told at the end.
        let appended = format!("{lib}\n{lib}");
        let said = write("copy", &appended).expect("refused");
        let why = said["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.contains("normalize_tags") && why.contains("lib.py"), "{why}");
        fs::write(dir.path().join("lib.py"), &appended).unwrap();
        let stop = |active: bool| run(&app, &json!({"session_id": "copy", "hook_event_name": "Stop", "stop_hook_active": active}), Client::Claude);
        let why = stop(false).expect("told at the end")["reason"].as_str().unwrap().to_owned();
        assert!(why.contains("normalize_tags") && why.contains("lib.py"), "{why}");
        assert_eq!(stop(false), None, "said once");
    }

    #[test]
    fn a_copy_but_for_its_values_is_refused_once_when_it_is_new() {
        let read = |name: &str, what: &str, most: &str| format!("export async function {name}(request) {{\n  const chunks = [];\n  let size = 0;\n  for await (const chunk of request) {{\n    size += chunk.length;\n    if (size > {most}) throw new Error('{what} request is too large');\n    chunks.push(chunk);\n  }}\n  const text = Buffer.concat(chunks).toString('utf8');\n  let value;\n  try {{\n    value = JSON.parse(text);\n  }} catch {{\n    throw new Error('{what} request must be valid JSON');\n  }}\n  if (!value || typeof value !== 'object') throw new Error('{what} request must be an object');\n  return value;\n}}\n");
        let dir = tempfile::tempdir().unwrap();
        let old = read("readToast", "Toast", "MAX_TOAST_BYTES");
        fs::write(dir.path().join("toast.mjs"), format!("const MAX_TOAST_BYTES = 4096;\n\n{old}")).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let said = |session: &str, path: &str, text: &str| {
            let answer = run(&app, &json!({"session_id": session, "tool_input": {"file_path": path, "content": text}}), Client::Claude)?;
            Some(answer["hookSpecificOutput"]["permissionDecisionReason"].as_str()?.to_owned())
        };
        let new = read("readBlock", "Block", "MAX_BLOCK_BYTES");
        let why = said("a", "block.mjs", &new).expect("refused");
        assert!(why.contains("- instead of `readBlock`: toast.mjs:3 `readToast`") && !why.contains("starts its work"), "{why}");
        assert!(why.contains("they differ only by 'Toast request is too large' / 'Block request is too large', ") && why.contains("MAX_TOAST_BYTES / MAX_BLOCK_BYTES: a parameter for each"), "{why}");
        assert!(why.contains("In `block.mjs`: `import { readToast } from './toast.mjs';`."), "{why}");
        assert_eq!(said("a", "block.mjs", &new), None, "the second try goes through");
        let edited = old.replace("4096", "8192").replace("MAX_TOAST_BYTES", "MAX_BYTES");
        assert_eq!(said("b", "toast.mjs", &edited), None, "an edit is no copy");
        fs::write(dir.path().join("toast.mjs"), format!("const MAX_TOAST_BYTES = 4096;\n\n{old}\nconsole.log(await readToast(process.stdin));\n")).unwrap();
        app.ready(|_, _| {}).unwrap();
        let why = said("c", "block.mjs", &new).expect("refused");
        assert!(why.contains("`toast.mjs` starts its work when it is loaded (line 22), so nothing can be imported from it. Move `readToast` from it to `shared.mjs` (a new file), exported, and import them in `toast.mjs` and in `block.mjs` with `import { readToast } from './shared.mjs';`."), "{why}");
        // What is about to leave its place is left to the end of the turn.
        run(&app, &json!({"session_id": "d", "prompt": "Move the readers of requests to a file of their own"}), Client::Claude);
        assert_eq!(said("d", "requests.mjs", &old), None);
        assert!(said("e", "requests.mjs", &old).is_some(), "nobody said it moves");
    }

    #[test]
    fn the_line_that_takes_it_is_of_the_modules_of_the_file() {
        let old = "function query(obj) {\n  const out = [];\n  for (const key of Object.keys(obj)) {\n    if (obj[key] == null) continue;\n    out.push(encodeURIComponent(key) + '=' + encodeURIComponent(obj[key]));\n  }\n  out.sort();\n  return out.length ? '?' + out.join('&') : '';\n}\n";
        for (name, after, line) in [
            ("a", "module.exports = { query };\n", "In `sub/b.js`: `const { query } = require('../a.js');`."),
            ("b", "module.exports = { other: 1 };\n", "In `sub/b.js`: add `query` to the `module.exports` of `b.js`, then `const { query } = require('../b.js');`."),
            ("c", "process.stdin.on('end', () => { process.exit(0); });\n", "`c.js` starts its work when it is loaded (line 11), so nothing can be imported from it. Move `query` from it to `shared.js` (a new file), given by its `module.exports`, and import them in `c.js` with `const { query } = require('./shared.js');` and in `sub/b.js` with `const { query } = require('../shared.js');`."),
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(format!("{name}.js")), format!("const fs = require('fs');\n{old}{after}")).unwrap();
            let cache = tempfile::tempdir().unwrap();
            let app = App::open(dir.path(), Some(cache.path())).unwrap();
            app.ready(|_, _| {}).unwrap();
            let answer = run(&app, &json!({"session_id": name, "tool_input": {"file_path": "sub/b.js", "content": old.replace("query", "toQs")}}), Client::Claude).unwrap();
            let why = answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
            assert!(why.contains(line), "{why}");
        }
    }

    #[test]
    fn a_browser_function_is_not_given_to_node_by_require() {
        let parse = "  function parse(raw) {\n    const out = [];\n    for (const line of raw.split('\\n')) {\n      const trimmed = line.trim();\n      if (trimmed.startsWith('#')) continue;\n      if (trimmed.length === 0) continue;\n      out.push(trimmed.toLowerCase());\n    }\n    if (out.length === 0) {\n      throw new Error('empty');\n    }\n    return out.join('\\n');\n  }\n";
        let widget = format!("(function () {{\n{parse}  window.Widget = {{ parse }};\n}})();\n");
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("public/js");
        fs::create_dir_all(&at).unwrap();
        fs::write(at.join("widget.js"), &widget).unwrap();
        fs::write(dir.path().join("package.json"), "{\"type\": \"commonjs\"}\n").unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let server = format!("'use strict';\n\n{parse}module.exports = {{ parse }};\n");
        let answer = run(&app, &json!({"session_id": "a", "tool_input": {"file_path": "src/server.js", "content": server}}), Client::Claude).expect("refused");
        let why = answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.contains("`parse` lives in a browser script, and this file runs in Node: to share it, put it in a file both can load."), "{why}");
        assert!(!why.contains("export `parse` from"), "{why}");
        assert!(!why.contains("require("), "{why}");
        // Two browser scripts: as before, and no `require`.
        let page = format!("(function () {{\n{parse}  document.title = parse('X');\n}})();\n");
        let answer = run(&app, &json!({"session_id": "b", "tool_input": {"file_path": "src/page.js", "content": page}}), Client::Claude).expect("refused");
        let why = answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(!why.contains("require("), "{why}");
        assert!(!why.contains("both can load"), "{why}");
    }

    #[test]
    fn a_copy_in_another_swift_target_is_not_told_to_call_across() {
        let body = "    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)\n    guard trimmed.hasPrefix(\"```\") else { return trimmed }\n    var lines = trimmed.split(separator: \"\\n\", omittingEmptySubsequences: false)\n    lines.removeFirst()\n    if lines.last?.trimmingCharacters(in: .whitespaces) == \"```\" {\n        lines.removeLast()\n    }\n    return lines.joined(separator: \"\\n\")\n";
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("Sources/App");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(dir.path().join("Package.swift"), "// swift-tools-version: 5.9\nimport PackageDescription\nlet package = Package(name: \"Demo\", targets: [.target(name: \"App\", dependencies: [\"Core\"]), .target(name: \"Core\")])\n").unwrap();
        fs::write(app_dir.join("Client.swift"), format!("import Foundation\n\npublic final class Client {{\n    static func extract(_ text: String) -> String {{\n{body}    }}\n}}\n")).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let dup = format!("import Foundation\n\nfunc strip(_ input: String) -> String {{\n{} }}\n", body.replace("text.trimmingCharacters", "input.trimmingCharacters"));
        let answer = run(&app, &json!({"session_id": "a", "tool_input": {"file_path": "Sources/Core/Dup.swift", "content": dup}}), Client::Claude).expect("refused");
        let why = answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.contains("keep the new one and call it from extract"), "{why}");
        assert!(why.contains("make it `public`"), "{why}");
        assert!(!why.contains("belongs to class `Client`"), "{why}");
    }

    #[test]
    fn a_copy_of_a_component_function_is_not_told_to_import_it_from_the_component() {
        let body = |name: &str| format!("function {name}(list: {{ percent: number; color_token: string }}[]): string {{\n  if (list.length === 0) return \"var(--color-surface-2)\";\n  const stops: string[] = [];\n  let acc = 0;\n  for (const it of list) {{\n    const start = acc;\n    const end = acc + it.percent;\n    const color = it.color_token ? `var(${{it.color_token}})` : \"var(--color-cat-outros)\";\n    stops.push(`${{color}} ${{start.toFixed(2)}}% ${{end.toFixed(2)}}%`);\n    acc = end;\n  }}\n  if (acc < 99.999) {{\n    stops.push(`var(--color-surface-2) ${{acc.toFixed(2)}}% 100%`);\n  }}\n  return `conic-gradient(from -90deg, ${{stops.join(\", \")}})`;\n}}\n");
        let refused = |card: &str| {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("Card.svelte"), card).unwrap();
            fs::write(dir.path().join("Other.svelte"), "<script lang=\"ts\">\n  let items: { percent: number; color_token: string }[] = [];\n</script>\n").unwrap();
            let cache = tempfile::tempdir().unwrap();
            let app = App::open(dir.path(), Some(cache.path())).unwrap();
            app.ready(|_, _| {}).unwrap();
            let write = format!("<script lang=\"ts\">\n  {}\n</script>\n", body("myGradient"));
            let answer = run(&app, &json!({"session_id": "a", "tool_input": {"file_path": "Other.svelte", "content": write}}), Client::Claude).expect("refused");
            answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().to_owned()
        };
        let why = refused(&format!("<script lang=\"ts\">\n  {}\n</script>\n", body("buildGradient")));
        assert!(why.contains("`buildGradient` stays inside its component: move it to a module that both import."), "{why}");
        assert!(!why.contains("import { buildGradient } from"), "{why}");
        let why = refused(&format!("<script module lang=\"ts\">\nexport {}\n</script>\n", body("buildGradient")));
        assert!(why.contains("import { buildGradient } from \"./Card.svelte\""), "{why}");
    }

    #[test]
    fn what_moves_or_is_mirrored_is_not_refused() {
        let size = "def human_size(n):\n    names = ['B', 'kB', 'MB']\n    i = 0\n    while n >= 1000 and i < len(names) - 1:\n        n /= 1000\n        i += 1\n    return f'{n:.1f} {names[i]}'\n";
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("app/text.py", &format!("import os\n\n\n{size}"));
        for name in ["one", "two", "three"] {
            let text = format!("def {name}(shop):\n    return shop.{name} + 1\n");
            write(&format!("scripts/{name}.py"), &text);
            write(&format!("plugin/scripts/{name}.py"), &text);
        }
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let refused = |session: &str, input: Value| run(&app, &json!({"session_id": session, "tool_input": input}), Client::Claude).is_some();
        let whole = |path: &str| json!({"file_path": path, "content": size});
        let added: String = size.lines().map(|l| format!("+{l}\n")).collect();
        let patch = |rest: &str| json!({"command": format!("*** Begin Patch\n*** Add File: lib/size.py\n{added}{rest}*** End Patch\n")});
        let cut: String = size.lines().map(|l| format!("-{l}\n")).collect();
        assert!(refused("a", patch("")));
        assert!(refused("b", patch("*** Update File: app/text.py\n@@\n-import os\n+import sys\n")), "it stays there");
        assert!(!refused("c", patch("*** Delete File: app/text.py\n")));
        assert!(!refused("d", patch(&format!("*** Update File: app/text.py\n@@\n{cut}"))));
        assert!(!refused("e", json!({"command": "*** Begin Patch\n*** Update File: app/text.py\n*** Move to: lib/text.py\n@@\n-import os\n+import sys\n*** End Patch\n"})));
        assert!(refused("f", whole("lib/size.py")));
        write("app/text.py", "import os\n");
        assert!(!refused("g", whole("lib/size.py")), "taken from its old place before");
        write("scripts/size.py", size);
        assert!(!refused("h", whole("plugin/scripts/size.py")), "two folders kept the same");
        assert!(refused("i", whole("plugin/size.py")), "another place of them");
        fs::remove_file(dir.path().join("scripts/size.py")).unwrap();
        assert!(!refused("j", whole("plugin/size.py")), "its file deleted before");
    }

    #[test]
    fn a_method_pasted_into_another_class_is_refused() {
        let class = |name: &str, method: &str, said: &str| format!("export class {name} {{\n  rows = [];\n\n  async {method}(path) {{\n    try {{\n      const res = await fetch(path);\n      if (!res.ok) {{\n        return false;\n      }}\n      const body = await res.json();\n      this.rows = body.rows;\n      this.at = Date.now();\n      return true;\n    }} catch (error) {{\n      console.error('{said}', error);\n      return false;\n    }}\n  }}\n}}\n");
        let (dir, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(dir.path().join("store.js"), class("Store", "load", "load failed")).unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let said = run(&app, &json!({"tool_input": {"file_path": "feed.js", "content": class("Feed", "refresh", "refresh failed")}}), Client::Claude).expect("refused");
        let said = said["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(said.contains("instead of `refresh`") && said.contains("'load failed' / 'refresh failed'"), "{said}");
    }

    #[test]
    fn another_writing_that_does_the_same_is_refused() {
        let (dir, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(dir.path().join("percent.go"), "package rew\n\n// Percent says how much of total is done, from 0 to 100.\nfunc Percent(done, total int) int {\n\tif total <= 0 {\n\t\treturn 0\n\t}\n\tp := done * 100 / total\n\tif p < 0 {\n\t\treturn 0\n\t}\n\tif p > 100 {\n\t\treturn 100\n\t}\n\treturn p\n}\n").unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let write = |text: &str| run(&app, &json!({"tool_input": {"file_path": "progress.go", "content": text}}), Client::Claude);
        let draft = "package rew\n\nfunc Progress(finished, all int) int {\n\tresult := 0\n\tif all > 0 {\n\t\tresult = finished * 100 / all\n\t}\n\tif result > 100 {\n\t\tresult = 100\n\t}\n\tif result < 0 {\n\t\tresult = 0\n\t}\n\treturn result\n}\n";
        assert_eq!(write(&draft.replace("result > 100", "result > 90")), None);
        let said = write(draft).expect("refused");
        let said = said["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(said.contains("instead of `Progress`") && said.contains("same results in all the situations tried"), "{said}");
    }

    /// `d.val(x)` on a `D2` receiver is not the `D1` method the same text
    /// calls on a `D1` receiver: the write goes through. On a `D1`
    /// receiver it is the same call, and is refused.
    #[test]
    fn a_call_on_another_receiver_is_not_refused() {
        let dir = tempfile::tempdir().unwrap();
        let code = "struct Base { virtual ~Base() {} virtual int val(int x) { return x + 1; } };\nstruct D1 : Base { int val(int x) override { return x + 100; } };\nstruct D2 : Base { int val(int x) override { return x + 200; } };\nint scoreViaD1(D1& d, int x, int y) {\n    int a = d.val(x);\n    int b = a * y;\n    int c = b - x;\n    if (c > 1000) { c = 1000; }\n    return c + y * 2 + a;\n}\n";
        fs::write(dir.path().join("a.cpp"), code).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let write = |text: &str| run(&app, &json!({"tool_input": {"file_path": "new.cpp", "content": text}}), Client::Claude);
        assert_eq!(write(&code.replace("scoreViaD1(D1&", "scoreViaD2(D2&")), None);
        let said = write(&code.replace("scoreViaD1", "scoreAgain")).expect("refused");
        let said = said["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(said.contains("instead of `scoreAgain`"), "{said}");
    }

    #[test]
    fn a_write_that_breaks_its_file_goes_on_and_is_told() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("page.js"), "import Radar from './radar';\n\nRadar();\n").unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        let edit = |new: &str| json!({"tool_input": {"file_path": "page.js", "old_string": "import Radar from", "new_string": new}});
        let told = run(&app, &edit("import Radarfrom"), Client::Claude).expect("told, were the project never read");
        let told = &told["hookSpecificOutput"];
        assert!(told["additionalContext"].as_str().unwrap().contains("page.js:1 `import Radarfrom './radar';`") && told["permissionDecision"].is_null(), "{told}");
        assert_eq!(run(&app, &edit("import Radars from"), Client::Claude), None);
        assert_eq!(run(&app, &edit("import Radarfrom"), Client::Cursor), None);
        // Right since Ruby 3.1.
        fs::write(dir.path().join("price.rb"), "class Price\n  def net\n    1\n  end\nend\n").unwrap();
        let ruby = json!({"tool_input": {"file_path": "price.rb", "old_string": "class Price\n", "new_string": "class Price\n  def gross = raise ArgumentError, \"no rate\"\n\n"}});
        assert_eq!(run(&app, &ruby, Client::Claude), None);
    }

    #[test]
    fn a_request_is_answered_with_what_exists() {
        let dir = tempfile::tempdir().unwrap();
        let original = "def merge_ranges(ranges):\n    \"\"\"Merge overlapping ranges.\"\"\"\n    out = []\n    for start, end in sorted(ranges):\n        if out and start <= out[-1][1]:\n            out[-1] = (out[-1][0], max(end, out[-1][1]))\n        else:\n            out.append((start, end))\n    return out\n";
        fs::write(dir.path().join("ranges.py"), original).unwrap();
        fs::write(dir.path().join("report.py"), "import ranges\n").unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        let ask = |text: &str| run(&app, &json!({"session_id": "a", "prompt": text}), Client::Claude);
        let request =
            "In report.py, add a function that merges the overlapping ranges and prints them.";
        assert_eq!(ask(request), None);
        app.ready(|_, _| {}).unwrap();
        let answer = ask(request).expect("a list");
        let text = answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(
            text.contains("- ranges.py:1 `merge_ranges`: def merge_ranges(ranges):"),
            "{text}"
        );
        assert_eq!(ask("/compact now please and thanks"), None);
        assert_eq!(ask("yes"), None);
    }

    #[test]
    fn a_request_names_at_most_six_functions() {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::new();
        for i in 0..30 {
            text.push_str(&format!("def redact_{i}(text):\n    \"\"\"Redact secrets from text, variant {i}.\"\"\"\n    return text.replace('secret{i}', '***')\n"));
        }
        for i in 0..15 {
            text.push_str(&format!("def chunk_{i}(items):\n    \"\"\"Split a list into chunks, variant {i}.\"\"\"\n    return [items[j:j+3] for j in range(0, len(items), 3)]\n"));
        }
        for i in 0..155 {
            text.push_str(&format!("def filler_{i}(x):\n    return x * {} - {i}\n", i + 2));
        }
        fs::write(dir.path().join("a.py"), text).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let answer = run(&app, &json!({"session_id": "a", "prompt": "split a list into chunks and redact secrets from text"}), Client::Claude).expect("a list");
        let text = answer["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        let listed = text.lines().filter(|l| l.starts_with("- ")).count();
        assert!((1..=LIST).contains(&listed), "{listed} functions:\n{text}");
    }

    #[test]
    fn alike_on_purpose_is_not_a_copy() {
        assert!(twins("src/posix/thread.c", "join_all", "src/windows/thread.c", "join_all", false));
        assert!(twins("a.js", "addListener", "b.js", "removeListener", false));
        assert!(twins("a.php", "Text.Lock.render", "b.php", "Rich.Lock.render", false));
        assert!(!twins("src/posix/a.c", "join_all", "src/thread.c", "join_all", false));
        assert!(!twins("a.js", "hexToRgb", "b.js", "hex2rgb", false));
        assert!(!twins("a.py", "merge", "b.py", "merge", false));
        assert!(!twins("a.py", "add_user", "b.py", "remove_group", false));
    }

    #[test]
    fn what_stands_inside_another_function_is_told_alone_only() {
        let wait = "async function waitFor(url, tries) {\n  for (let i = 0; i < tries; i++) {\n    try {\n      const answer = await fetch(url);\n      if (answer.ok) return answer;\n    } catch (e) {\n      last = e;\n    }\n    await sleep(100);\n  }\n  throw new Error(`no answer from ${url}`);\n}\n";
        let page = |name: &str| format!("export function {name}(socket) {{\n  const loaded = () => new Promise((resolve) => {{\n    const heard = (d) => {{\n      if (d.method === 'Page.loadEventFired') {{\n        listeners.splice(listeners.indexOf(heard), 1);\n        clearTimeout(timer);\n        count += 1;\n        resolve(d.params.timestamp);\n      }}\n    }};\n    listeners.push(heard);\n  }});\n  return loaded;\n}}\n");
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("smoke.mjs"), format!("{}\nexport {wait}", page("smoke"))).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let app = App::open(dir.path(), Some(cache.path())).unwrap();
        app.ready(|_, _| {}).unwrap();
        let other = page("draw").replace("  return loaded;", "  socket.send('x');\n  socket.ping(3);\n  socket.close();\n  return [loaded, socket.id, other(socket), 4];");
        let answer = run(&app, &json!({"session_id": "a", "tool_input": {"file_path": "og.mjs", "content": format!("{other}\n{wait}")}}), Client::Claude).expect("refused");
        let why = answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.contains("instead of `waitFor`") && !why.contains("instead of `loaded`") && !why.contains("instead of `heard`"), "{why}");
    }

    #[test]
    fn a_refusal_says_how_the_function_can_be_called() {
        let body = "    totals = {}\n    for record in records:\n        if record.kind not in totals:\n            totals[record.kind] = []\n        totals[record.kind].append(record.size)\n    out = {}\n    for kind, sizes in totals.items():\n        out[kind] = sum(sizes[:limit]) / len(sizes)\n    return out\n";
        let function = |name: &str| format!("def {name}(records, limit):\n{body}");
        let within = |text: &str| text.lines().map(|l| format!("    {l}\n")).collect::<String>();
        let said = |at: &str, text: &str, new: &str| {
            let dir = tempfile::tempdir().unwrap();
            for folder in ["shop/core", "shop/web"] {
                fs::create_dir_all(dir.path().join(folder)).unwrap();
            }
            for path in ["shop/__init__.py", "shop/core/__init__.py", "shop/web/__init__.py"] {
                fs::write(dir.path().join(path), "").unwrap();
            }
            fs::write(dir.path().join(at), text).unwrap();
            let cache = tempfile::tempdir().unwrap();
            let app = App::open(dir.path(), Some(cache.path())).unwrap();
            app.ready(|_, _| {}).unwrap();
            let answer = run(&app, &json!({"session_id": "a", "tool_input": {"file_path": new, "content": function("average")}}), Client::Claude).expect("refused");
            answer["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().to_owned()
        };
        let has = |why: &str, what: &str| assert!(why.contains(what), "{what}\n{why}");
        has(&said("shop/core/stats.py", &function("mean"), "shop/core/more.py"), "In `shop/core/more.py`: `from shop.core.stats import mean`.");
        has(&said("shop/core/stats.py", &function("mean"), "shop/web/views.py"), "In `shop/web/views.py`: `from shop.core.stats import mean`.");
        let why = said("shop/core/text-tools.py", &function("mean"), "shop/web/views.py");
        has(&why, "`shop/core/text-tools.py` has a name that Python cannot import, so nothing can be imported from it. Move `mean` from it to `shop/core/shared.py` (a new file), and import them in `shop/web/views.py` with `from shop.core.shared import mean`, and in `shop/core/text-tools.py` by the way it is run.");
        let why = said("a.py", &format!("def build(x):\n{}    return mean(x, 3)\n", within(&function("mean"))), "b.py");
        has(&why, "`mean` is written inside `build`: nothing else can call it. Lift it out of there");
        has(&why, "In `b.py`: `from a import mean`.");
        assert!(!why.contains("Call it, or give it"), "{why}");
        let class = |head: &str, body: &str| format!("class Report:\n{head}{}", within(body));
        let why = said("a.py", &class("", &function("mean").replace("(records", "(self, records")), "b.py");
        has(&why, "`Report.mean`");
        has(&why, "`mean` is a method of `Report` and reads nothing of its object. Lift it out of the class.");
        let why = said("a.py", &class("", &function("mean").replace("(records", "(self, records").replace("[:limit]", "[:self.top]")), "b.py");
        has(&why, "`mean` is a method of `Report`: call it on a `Report`.");
        assert!(!why.contains("import mean"), "{why}");
        has(&said("a.py", &class("    @staticmethod\n", &function("mean")), "b.py"), "in `b.py`, `from a import Report`, then `Report.mean(…)`.");
    }

    #[test]
    fn a_request_to_move_is_heard() {
        for text in ["Move the parser to its own file", "split hook.rs in two", "Please extract a helper and rename it"] {
            assert!(moves(text), "{text}");
        }
        assert!(!moves("Add a blocklist to the settings") && !moves("track the movement of the mouse"));
    }

    #[test]
    fn what_ran_and_what_a_bundler_made_are_left() {
        for path in ["migrations/m1_a.php", "app/Migrations/0002_b.py", "db/migrate/3_c.rb", "alembic/versions/4_d.py"] {
            assert!(migration(path), "{path}");
        }
        assert!(!migration("src/migrations.py") && !migration("migrate/run.py") && !migration("api/versions/v1.py"));
        let bundle = "// city-policy.ts\nvar AGE = 5;\nfunction cityEntry(a) {\n  return a;\n}\n";
        assert!(marked(bundle, "city-policy.ts") && marked(bundle, "ui/city-policy.ts") && marked("// ../ui/city-policy.ts\n", "ui/city-policy.ts"));
        assert!(!marked(bundle, "policy.ts") && !marked("// Like city-policy.ts\nvar AGE = 5;\n", "city-policy.ts"));
    }

    #[test]
    fn a_bundle_is_told_from_a_copy() {
        assert!(built("ui/TapbackActions.mjs", "tapback-actions.ts") && built("src/a.tsx", "dist/a.js") && built("src/list.ts", "dist/card.js") && built("card.js", "src/card.js"));
        assert!(!built("a.ts", "lib/a.ts") && !built("a.mjs", "b.ts") && !built("a.py", "a.js"));
    }

    #[test]
    fn what_makes_an_object_is_not_to_be_called_instead() {
        for (path, name) in [("a.py", "Shop.__init__"), ("a.cpp", "Shop.Shop"), ("src/Shop.cs", "Shop"), ("a.go", "_")] {
            assert!(uncallable(path, name), "{name}");
        }
        for (path, name) in [("a.py", "Shop.open"), ("src/Shop.cs", "Open"), ("src/Shop.tsx", "Shop"), ("a.rs", "Shop.new")] {
            assert!(!uncallable(path, name), "{name}");
        }
    }

    #[test]
    fn the_end_of_a_turn_of_cursor_is_read() {
        let end = |status: &str, times: u32| at_the_end(&json!({"hook_event_name": "stop", "conversation_id": "c", "status": status, "loop_count": times}));
        assert_eq!(end("completed", 0), Some(json!({"hook_event_name": "Stop", "conversation_id": "c", "stop_hook_active": false})));
        assert_eq!(end("completed", 1).unwrap()["stop_hook_active"], true);
        assert_eq!(end("aborted", 0), None);
    }

    #[test]
    fn a_declaration_is_one_line() {
        let python = "@classmethod\ndef from_header(\n    cls,\n    value: str,\n) -> Self:\n    return 1\n";
        assert_eq!(declaration(python), "def from_header( cls, value: str, ) -> Self:");
        assert_eq!(declaration("@click.option(\n    '--type',\n    type=click.Choice(['a']),\n)\ndef write(a):\n    pass\n"), "def write(a):");
        for (source, said) in [
            ("[[nodiscard]] std::size_t digits( std::size_t n ) noexcept\n{", "std::size_t digits( std::size_t n ) noexcept"),
            ("@Override public void close() {", "public void close()"),
            ("@available(iOS 13, *) @MainActor func show() {", "func show()"),
            ("[HttpGet(\"{id}\")] public User Get(int id)\n{", "public User Get(int id)"),
            ("#[inline] fn f() {", "fn f()"),
            ("@Test\nfun f() {", "fun f()"),
        ] {
            assert_eq!(declaration(source), said);
        }
        assert_eq!(declaration("#[inline]\npub fn f(a: &[u8]) -> usize {\n    a.len()\n}"), "pub fn f(a: &[u8]) -> usize");
    }

    #[test]
    fn a_long_value_is_cut_at_a_word_with_a_mark() {
        let long = "unless status.zero? and the cache was cold at all today and tomorrow too";
        assert_eq!(short(long), "unless status.zero? and the cache was cold at all today and…");
        assert_eq!(short("short value"), "short value");
        let head = format!("fn {}({}last: usize) {{", "f".repeat(40), "alpha: usize, ".repeat(12));
        let said = declaration(&head);
        assert!(said.ends_with('…') && said.starts_with("fn fff") && said.chars().count() <= 201, "{said}");
    }

    /// As Muse Code 1.5.5 sends them.
    #[test]
    fn the_writes_of_muse_code_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("a.py"), "x = 1\ny = 1\n").unwrap();
        let whole = json!({"path": "b.py", "content": "z = 3\n"});
        assert_eq!(after(&root, &whole).unwrap(), [("b.py".to_owned(), "z = 3\n".to_owned())]);
        let part = json!({"path": "a.py", "find": "y = 1", "replace": "y = 2"});
        assert_eq!(after(&root, &part).unwrap(), [("a.py".to_owned(), "x = 1\ny = 2\n".to_owned())]);
        assert_eq!(after(&root, &json!({"file_path": "a.py", "edits": [{"old_str": "x = 1\n", "new_str": "x = 9\n"}]})).unwrap(), [("a.py".to_owned(), "x = 9\ny = 1\n".to_owned())]);
    }

    #[test]
    fn a_patch_is_followed_file_by_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("a.py"), "import os\n\ndef f():\n    return 1\n").unwrap();
        let patch = "*** Begin Patch\n*** Update File: a.py\n@@ def f():\n def f():\n-    return 1\n+    return 2\n*** Add File: b/c.py\n+x = 1\n+\n*** Delete File: d.py\n*** Update File: gone.py\n@@\n-a\n+b\n*** Add File: ../out.py\n+x\n*** End Patch\n";
        assert_eq!(
            after(&root, &json!({"command": patch})).unwrap(),
            [
                (
                    "a.py".to_owned(),
                    "import os\n\ndef f():\n    return 2\n".to_owned()
                ),
                ("b/c.py".to_owned(), "x = 1\n\n".to_owned()),
                ("d.py".to_owned(), String::new()),
                // `App::named` says whether it is in the project: one may stand in a folder of it.
                ("../out.py".to_owned(), "x\n".to_owned()),
            ]
        );
    }
}
