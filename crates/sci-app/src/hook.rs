//! `sci hook`: called by the agent's own client, so that what exists is seen
//! without being looked for.
//!
//! - When a request arrives: a short list of functions that may do a part of it.
//! - Before a write that repeats what the project has: the write is refused
//!   once, with the existing source. The same write sent again goes through.
//! - Before a write that an existing function might shorten: a note.
use crate::antigravity;
use sci_app::explain;
use sci_app::libraries::said;
use sci_app::{App, Ready, LEAST};
use sci_find::{terms, way};
use sci_engine::helpers::{Ask, Helper};
use sci_engine::pair::Text;
use sci_engine::reuse::Written;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Lines of each existing function shown in the refusal.
const LINES: usize = 60;
/// Shorter functions are not worth an interruption.
const WORTH: u32 = 3;
/// A helper this likely is worth one refusal: it costs the agent a turn, and
/// six in fifteen were right from 0.7 on. This likely, a note: it costs a line.
const REFUSED: f32 = 0.9;
const NOTED: f32 = 0.2;
/// A copy this likely to be worth merging is worth a refusal; from `LEAST` on, a note.
const COPY: f32 = 0.7;
/// This likely to do the same job in other words, a write is refused once;
/// from the second on, it is noted.
const SAME_JOB: f32 = 0.9;
const MAYBE_SAME: f32 = 0.5;
/// A function already in the answer to the request is named again from here on.
const AGAIN: f32 = 0.3;
/// A request is answered when its best function reaches the first, with those
/// that reach the second: a line costs little and nothing is interrupted.
const LISTED: (f32, f32) = (0.08, 0.03);
const LIST: usize = 6;
/// The request may describe a function that exists: the first answers of a search by its words join
/// the list from the first closeness on, and make one alone when the best reaches the second. On
/// 1,000 such requests the function was shown 797 times without them, 838 with.
const ASKED: usize = 2;
const ASKED_CLOSE: (f32, f32) = (0.35, 0.45);
/// The same for functions of libraries, in a request and in a note.
const LIBRARY_LISTED: f32 = 0.2;
const LIBRARY_NOTED: f32 = 0.3;
/// Packages never read on this machine are read behind the answer: one alone
/// can take seconds.
const LIBRARY_PATIENCE: Duration = Duration::ZERO;
/// Characters read of a request.
const REQUEST: usize = 4000;

/// How long changed files may hold the answer; the rest is read behind it.
const PATIENCE: Duration = Duration::from_millis(500);
/// After this the client goes on without us, whatever happens.
const LAST: Duration = Duration::from_secs(8);

/// Whose words the call and the answer are in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Client {
    /// Claude Code, Codex and the plugin of opencode.
    Claude,
    Cursor,
    Antigravity,
}

/// Answer the client on standard input. Whatever goes wrong here, the write
/// goes on: some clients take a failing hook for a refusal. `root`: asked for
/// on the command line, else the folder the client works in.
pub fn main(root: Option<PathBuf>, client: Client) {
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
        let call = if client == Client::Antigravity { antigravity::read(&root, &call)? } else { call };
        let app = App::open(&root, None).ok()?.patient(PATIENCE);
        let answer = run(&app, &call, client);
        app.finish();
        if client == Client::Antigravity { antigravity::answer(&answer?) } else { answer }
    });
    if let Ok(Some(answer)) = answer {
        // The client may be gone.
        let _ = writeln!(std::io::stdout(), "{answer}");
    }
    std::process::exit(0);
}

/// The answer for the client, or nothing: a hook that fails must not stop work.
pub fn run(app: &App, call: &Value, client: Client) -> Option<Value> {
    let session = call["session_id"]
        .as_str()
        .or_else(|| call["conversation_id"].as_str())
        .unwrap_or("");
    let mut memory = Memory::open(app, session);
    if let Some(prompt) = call["prompt"].as_str() {
        return on_request(app, prompt, &mut memory);
    }
    let root = app.engine().root();
    let files = after(root, call.get("tool_input").or_else(|| call.get("input"))?)?;
    let ready = app.ready(|_, _| {}).ok()?;
    let request = memory.request();
    let written: Vec<Written> = files
        .iter()
        .flat_map(|(path, text)| {
            app.engine()
                .before_writing(&ready.functions, path, text, &request, 2)
        })
        .collect();
    let refusals: Vec<String> = written
        .iter()
        .filter_map(|w| refusal(app, w, &mut memory))
        .collect();
    if refusals.is_empty() {
        // These clients have no way to carry a note.
        if client != Client::Claude {
            return None;
        }
        let mut notes: Vec<String> = written
            .iter()
            .filter_map(|w| note(app, w, &mut memory))
            .collect();
        for (path, text) in &files {
            notes.extend(library_note(app, &ready, path, text, &request, &written, &mut memory));
        }
        if notes.is_empty() {
            return None;
        }
        memory.save()?;
        return Some(json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "additionalContext": notes.join("\n"),
        }}));
    }
    // Not remembered, not refused: the second try must always go through.
    memory.save()?;
    let reason = format!(
        "Write not applied, once: this project already has a part of this code.\n\n{}\nIf one of \
         these does the work, import it and call it, or give it the parameter it lacks. If none \
         fits, send the same write again: it will be accepted.",
        refusals.join("\n")
    );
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

fn on_request(app: &App, prompt: &str, memory: &mut Memory) -> Option<Value> {
    let end = prompt
        .char_indices()
        .nth(REQUEST)
        .map_or(prompt.len(), |c| c.0);
    let request = &prompt[..end];
    if request.starts_with('/') || request.split_whitespace().count() < 4 {
        return None;
    }
    memory.ask(request)?;
    let ready = app.ready(|_, _| {}).ok()?;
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
    if asked.first().is_some_and(|c| c.close >= close) {
        for c in asked.into_iter().filter(|c| c.close >= ASKED_CLOSE.0 && !named(&c.name)) {
            if !found.iter().any(|h| h.path == c.path && h.lines == c.lines) {
                found.push(Helper { path: c.path, name: c.name, lines: c.lines, chance: 0.0 });
            }
        }
    }
    let mut lines = Vec::new();
    for h in &found {
        memory.told.insert(format!("listed {}:{}", h.path, h.name));
        lines.push(line(app, h));
    }
    memory.save()?;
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
fn line(app: &App, h: &Helper) -> String {
    let source = app.lines_of(&h.path, h.lines, 30);
    format!("- {}:{} `{}`: {}", h.path, h.lines.0, h.name, declaration(&source))
}

/// The words of a function before its body, on one line, marks left out.
fn declaration(source: &str) -> String {
    let mut out = String::new();
    let mut open = 0;
    for line in source.lines().map(str::trim) {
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
    let end = out.char_indices().nth(200).map_or(out.len(), |c| c.0);
    out[..end].trim_end_matches(['{', ' ']).to_owned()
}

const SYSTEMS: [&str; 24] = [
    "windows", "win", "win32", "win64", "posix", "unix", "linux", "darwin", "macos", "mac", "osx", "bsd", "freebsd", "android", "ios", "wasm", "arm", "arm64",
    "aarch64", "x86", "x64", "amd64", "neon", "sse",
];
/// Alike on purpose: the same function for another system, the opposite operation, the same method
/// of a sibling class. One cannot stand for the other, so nothing is refused for it.
fn twins(path: &str, name: &str, other_path: &str, other: &str) -> bool {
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
    let split = |n: &str| n.rsplit_once(['.', ':']).map_or((String::new(), n.to_owned()), |(c, n)| (c.to_owned(), n.to_owned()));
    let ((class, own), (other_class, twin)) = (split(name), split(other));
    if own == twin {
        return !class.is_empty() && !other_class.is_empty() && class != other_class;
    }
    way::inverse(&own, &twin)
}

fn likely(chance: f32, to: &str) -> String {
    format!("{} % likely to {to}", (chance * 100.0).round())
}

fn refusal(app: &App, w: &Written, memory: &mut Memory) -> Option<String> {
    let copies = w
        .candidates
        .iter()
        .filter(|c| c.chance.is_some_and(|x| x >= COPY) || c.again.is_some_and(|x| x >= SAME_JOB))
        .filter(|c| !twins(&w.path, &w.name, &c.path, &c.name))
        .filter(|c| c.lines.1 - c.lines.0 + 1 >= WORTH)
        .map(|c| {
            (
                &c.path,
                &c.name,
                c.lines,
                c.told.filter(|x| *x >= LEAST).map_or("close to what you write".into(), |x| likely(x, "be worth calling or sharing")),
            )
        });
    let helpers = w
        .helpers
        .iter()
        .filter(|h| h.chance >= REFUSED && h.lines.1 - h.lines.0 + 1 >= WORTH)
        .map(|h| (&h.path, &h.name, h.lines, likely(h.chance, "do a part of it")));
    let mut found: Vec<_> = copies.collect();
    for h in helpers {
        if !found.iter().any(|c| c.2 == h.2 && c.0 == h.0) {
            found.push(h);
        }
    }
    found.truncate(3);
    if found.is_empty() || !memory.told.insert(format!("{}:{}", w.path, w.name)) {
        return None;
    }
    let mut out = format!("You are writing `{}`. This project already has:\n", w.name);
    for (path, name, lines, what) in found {
        memory.told.insert(format!("{path}:{name}"));
        out.push_str(&format!(
            "\n{path}:{} `{name}` ({what})\n```\n{}\n```\n",
            lines.0,
            app.lines_of(path, lines, LINES)
        ));
    }
    Some(out)
}

/// Said once for each function that may help.
fn note(app: &App, w: &Written, memory: &mut Memory) -> Option<String> {
    let again: Vec<Helper> = w
        .candidates
        .iter()
        .filter(|c| c.again.is_some_and(|x| x >= MAYBE_SAME) || c.chance.is_some_and(|x| x >= LEAST))
        .filter(|c| c.lines.1 - c.lines.0 + 1 >= WORTH)
        .map(|c| Helper { path: c.path.clone(), name: c.name.clone(), lines: c.lines, chance: c.likely().unwrap_or(0.0) })
        .filter(|h| memory.told.insert(format!("{}:{}", h.path, h.name)))
        .take(2)
        .collect();
    let namesake = || w.candidates.iter().find(|c| w.new && explain::namesakes(&w.name, &c.name) && !twins(&w.path, &w.name, &c.path, &c.name));
    let named: Vec<String> = again
        .is_empty()
        .then(namesake)
        .flatten()
        .map(|c| Helper { path: c.path.clone(), name: c.name.clone(), lines: c.lines, chance: 0.0 })
        .filter(|h| memory.told.insert(format!("{}:{}", h.path, h.name)))
        .map(|h| format!("{} (nearly the same name)", line(app, &h)))
        .into_iter()
        .collect();
    if again.is_empty() && named.is_empty() && w.helpers.iter().all(|h| h.chance < NOTED) {
        return None;
    }
    let mut lines: Vec<String> = w
        .helpers
        .iter()
        .filter(|h| h.chance >= NOTED / 2.0)
        .filter(|h| {
            let name = format!("{}:{}", h.path, h.name);
            let listed = memory.told.contains(&format!("listed {name}"));
            (h.chance >= AGAIN || !listed) && memory.told.insert(name)
        })
        .take(4)
        .map(|h| line(app, h))
        .collect();
    let same: Vec<String> = again.iter().map(|h| format!("{} (close to it)", line(app, h))).collect();
    lines.splice(0..0, same.into_iter().chain(named));
    (!lines.is_empty()).then(|| {
        format!(
            "sci: `{}` may repeat a part of these functions of the project. If one fits, call it \
             instead.\n{}",
            w.name,
            lines.join("\n")
        )
    })
}

/// What a library already does of the functions about to be written.
fn library_note(app: &App, ready: &Ready, path: &str, text: &str, request: &str, written: &[Written], memory: &mut Memory) -> Option<String> {
    let new: Vec<&Written> = written.iter().filter(|w| w.path == path && w.new).take(6).collect();
    if new.is_empty() {
        return None;
    }
    let read = Text::read(path, text.to_owned())?;
    let mut lines = Vec::new();
    for w in new {
        let Some(node) = read.at_line(w.lines.0) else { continue };
        let side = read.side(node);
        let ask = Ask { request, side: Some(&side), path };
        let found = app.in_libraries(ready, &ask, text, LIBRARY_NOTED, 2, LIBRARY_PATIENCE);
        let new = found.iter().filter(|f| memory.told.insert(format!("library:{}", sci_libs::api::full(&f.entry))));
        lines.extend(new.map(|f| format!("{} (for `{}`)", said(f), w.name)));
    }
    (!lines.is_empty()).then(|| format!("sci: a library this project already has may do this. If one fits, call it instead.\n{}", lines.join("\n")))
}

/// What was asked and said in a session.
struct Memory {
    file: PathBuf,
    /// Functions written that were refused, and existing ones already shown.
    told: BTreeSet<String>,
}

impl Memory {
    fn open(app: &App, session: &str) -> Self {
        let name: String = session
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(80)
            .chain("s".chars())
            .collect();
        let file = app.engine().cache().join("sessions").join(name);
        let told = std::fs::read_to_string(&file).unwrap_or_default();
        Self {
            told: told.lines().map(str::to_owned).collect(),
            file,
        }
    }

    fn save(&self) -> Option<()> {
        std::fs::create_dir_all(self.file.parent()?).ok()?;
        let lines: Vec<&str> = self.told.iter().map(String::as_str).collect();
        std::fs::write(&self.file, lines.join("\n")).ok()
    }

    fn ask(&self, request: &str) -> Option<()> {
        std::fs::create_dir_all(self.file.parent()?).ok()?;
        std::fs::write(self.file.with_extension("asked"), request).ok()
    }

    fn request(&self) -> String {
        std::fs::read_to_string(self.file.with_extension("asked")).unwrap_or_default()
    }
}

/// Path and content of each file once the call is done. `None` when the call is
/// not a write that can be followed.
fn after(root: &Path, input: &Value) -> Option<Vec<(String, String)>> {
    let field = |v: &Value, names: [&str; 2]| -> Option<String> {
        names.iter().find_map(|n| v[*n].as_str()).map(str::to_owned)
    };
    let patch = [&input["command"], &input["patchText"], &input["patch"]]
        .into_iter()
        .find_map(|p| p.as_str().filter(|p| p.contains("*** Begin Patch")));
    if let Some(patch) = patch {
        return Some(patched(root, patch));
    }
    let file =
        field(input, ["file_path", "filePath"]).or_else(|| field(input, ["path", "path"]))?;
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
        let from = field(edit, ["old_string", "oldString"])?;
        let to = field(edit, ["new_string", "newString"])?;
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
    String::from_utf8(sci_engine::files::read(path).ok()?).ok()
}

/// Full and relative path of a file of the project.
fn inside(root: &Path, file: &str) -> Option<(PathBuf, String)> {
    let full = root.join(file);
    let rel = match full.strip_prefix(root) {
        Ok(rel) => rel.to_str()?.to_owned(),
        // The client may name the project through a symbolic link.
        Err(_) => {
            let real = full.parent()?.canonicalize().ok()?.join(full.file_name()?);
            real.strip_prefix(root).ok()?.to_str()?.to_owned()
        }
    };
    (!rel.split('/').any(|p| p == "..")).then_some((full, rel))
}

/// Files an `apply_patch` text writes. One that does not apply is left out:
/// the client will refuse it itself.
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
                    f.0 = rel;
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
    fn a_copy_is_refused_once_with_the_source_of_the_original() {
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
        let answer = run(&app, &call("a", &copy), Client::Claude).expect("refused");
        let why = answer["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap();
        assert!(why.contains("ranges.py:1 `merge_ranges`") && why.contains("max(end"));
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
        let answer = ask(request).expect("a list");
        let text = answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(
            text.contains("- ranges.py:1 `merge_ranges`: def merge_ranges(ranges):"),
            "{text}"
        );
        assert_eq!(Memory::open(&app, "a").request(), request);
        assert_eq!(ask("/compact now please and thanks"), None);
        assert_eq!(ask("yes"), None);
    }

    #[test]
    fn alike_on_purpose_is_not_a_copy() {
        assert!(twins("src/posix/thread.c", "join_all", "src/windows/thread.c", "join_all"));
        assert!(twins("a.js", "addListener", "b.js", "removeListener"));
        assert!(twins("a.php", "Text.Lock.render", "b.php", "Rich.Lock.render"));
        assert!(!twins("src/posix/a.c", "join_all", "src/thread.c", "join_all"));
        assert!(!twins("a.js", "hexToRgb", "b.js", "hex2rgb"));
        assert!(!twins("a.py", "merge", "b.py", "merge"));
        assert!(!twins("a.py", "add_user", "b.py", "remove_group"));
    }

    #[test]
    fn a_declaration_is_one_line() {
        let python = "@classmethod\ndef from_header(\n    cls,\n    value: str,\n) -> Self:\n    return 1\n";
        assert_eq!(declaration(python), "def from_header( cls, value: str, ) -> Self:");
        assert_eq!(declaration("@click.option(\n    '--type',\n    type=click.Choice(['a']),\n)\ndef write(a):\n    pass\n"), "def write(a):");
        assert_eq!(declaration("#[inline]\npub fn f(a: &[u8]) -> usize {\n    a.len()\n}"), "pub fn f(a: &[u8]) -> usize");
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
            ]
        );
    }
}
