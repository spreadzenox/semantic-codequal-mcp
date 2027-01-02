//! `sci init`: tell the agents of this project about sci. Three things per
//! client: the tools (MCP), the hook that shows existing code before a copy is
//! written, and one line of instructions. Nothing outside the project is
//! touched, nothing already there is lost, and running it again changes nothing.
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

type AnyError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Claude,
    Codex,
    Cursor,
    Opencode,
    Antigravity,
    Muse,
}

const OPEN: &str = "<!-- sci -->";
const CLOSE: &str = "<!-- /sci -->";
const LINE: &str = "Search this project for existing functions before writing code, and call them \
                    instead of writing them again: `sci find <what it should do>`. After your \
                    edits, run `sci check` and reuse what it reports. Before you end a change \
                    that adds code, run `sci check --list` once: it lists, without judging, what \
                    in the change may be written elsewhere too. Open both places of what may \
                    matter, write it once where a maintainer would want it, and leave the rest. \
                    Then look for what is slow in the functions you touched: work that grows \
                    faster than the data it is given, a request, a query or a file read for each \
                    element, the same thing worked out again and again. Repair what is worth it, \
                    without changing what it does, its order nor its errors. \
                    When you are asked to clean or shorten what is already there, run `sci clean` \
                    and follow it: it gives the work step by step.";

const PLUGIN: &str = r#"// Written by `sci init`. Shows the existing functions of the project to the agent.
import { spawnSync } from "node:child_process";

const ask = (call) => {
  const run = spawnSync("sci", ["hook"], { input: JSON.stringify(call), encoding: "utf8", timeout: 20000 });
  try { return JSON.parse(run.stdout).hookSpecificOutput; } catch { return {}; }
};

export default {
  id: "sci",
  setup: async (ctx) => {
    const said = new Map();
    const say = (session, text) => text && said.set(session, [...(said.get(session) ?? []), text]);
    await ctx.session.hook("prompt", (event) => {
      say(event.sessionID, ask({ session_id: event.sessionID, prompt: event.prompt.text }).additionalContext);
    });
    await ctx.session.hook("context", (event) => {
      for (const text of said.get(event.sessionID) ?? []) event.system.push({ type: "text", text });
    });
    await ctx.tool.hook("execute.before", (call) => {
      if (!["edit", "write", "multiedit", "patch", "apply_patch"].includes(call.tool)) return;
      const answer = ask({ session_id: call.sessionID, tool_input: call.input });
      if (answer.permissionDecision === "deny") throw new Error(answer.permissionDecisionReason);
      say(call.sessionID, answer.additionalContext);
    });
  },
};
"#;

impl Client {
    pub const ALL: [Self; 6] = [Self::Claude, Self::Codex, Self::Cursor, Self::Opencode, Self::Antigravity, Self::Muse];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Opencode => "opencode",
            Self::Antigravity => "antigravity",
            Self::Muse => "muse",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Already used in this project, or installed on this machine.
    fn used(self, root: &Path) -> bool {
        let (here, program): (&[&str], &str) = match self {
            Self::Claude => (&[".claude", ".mcp.json", "CLAUDE.md"], "claude"),
            Self::Codex => (&[".codex"], "codex"),
            Self::Cursor => (&[".cursor"], "cursor-agent"),
            Self::Opencode => (&[".opencode", "opencode.json"], "opencode"),
            Self::Antigravity => (&[".agents/mcp_config.json", ".agents/hooks.json"], "agy"),
            Self::Muse => (&[".muse"], "muse"),
        };
        here.iter().any(|p| root.join(p).exists())
            || std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| {
                    dir.join(program).is_file() || dir.join(format!("{program}.exe")).is_file()
                })
            })
    }
}

/// One file to write: relative path, text before, text after. `to` is
/// where it is written: the file itself, or the file a link inside the
/// project leads to.
struct Write {
    path: String,
    old: Option<String>,
    new: String,
    to: PathBuf,
    link: Option<String>,
}

/// Whether what changed in a file, from `old` to `new`, is what [`run`] writes and nothing else.
pub fn wrote(path: &str, old: &str, new: &str) -> bool {
    let here = |p: &str| path.strip_suffix(p).is_some_and(|up| up.is_empty() || up.ends_with('/'));
    Client::ALL.into_iter().flat_map(files).filter(|(p, _)| here(p)).any(|(_, change)| change(old).is_ok_and(|text| text == new))
}

/// What became of each file, or would, and what is left to do by hand.
#[derive(Debug)]
pub struct Done {
    /// `created`, `would update`, `unchanged`, and the path.
    pub files: Vec<(&'static str, String)>,
    /// Said about a file, a link followed or left alone among them.
    pub said: Vec<String>,
    pub note: Option<&'static str>,
}

impl Done {
    pub fn lines(&self) -> Vec<String> {
        let gap = |verb: &str| if verb == SAME { "  " } else { "    " };
        self.files.iter().map(|(verb, path)| format!("{verb}{}{path}", gap(verb))).chain(self.said.iter().cloned()).chain(self.note.map(str::to_owned)).collect()
    }

    pub fn json(&self, dry: bool) -> Value {
        let files: Vec<Value> = self.files.iter().map(|(verb, path)| {
            let told = match verb.strip_prefix("would ").unwrap_or(verb) {
                "create" | "created" => "created",
                "remove" | "removed" => "removed",
                "unchanged" => "unchanged",
                _ => "updated",
            };
            json!({"path": path, "change": told})
        }).collect();
        let mut notes: Vec<&str> = self.said.iter().map(String::as_str).collect();
        notes.extend(self.note);
        let note = if notes.is_empty() { Value::Null } else { json!(notes.join("\n")) };
        json!({"dry_run": dry, "files": files, "note": note})
    }
}

const SAME: &str = "unchanged";

/// Every file is planned before any is written: a refusal leaves no half.
pub fn run(root: &Path, clients: &[Client], dry: bool) -> Result<Done, AnyError> {
    let found: Vec<Client>;
    let clients = if clients.is_empty() {
        found = Client::ALL.into_iter().filter(|c| c.used(root)).collect();
        if found.is_empty() {
            return Err(
                "no known agent here; name one: sci init claude|codex|cursor|opencode|antigravity|muse".into(),
            );
        }
        &found[..]
    } else {
        clients
    };
    let mut plan: Vec<Write> = Vec::new();
    let mut extra: Vec<String> = Vec::new();
    for client in clients {
        for (path, change) in files(*client) {
            // A link out of the project is left alone; the rest is done.
            let at = match existing(root, &path)? {
                Found::Outside(line) => {
                    if !extra.contains(&line) {
                        extra.push(line);
                    }
                    continue;
                }
                Found::At(at) => at,
            };
            // Two clients may share a file (AGENTS.md), or reach it by a link.
            let pos = match plan.iter().position(|w| w.path == at.path) {
                Some(pos) => pos,
                None => {
                    plan.push(Write {
                        new: at.old.clone().unwrap_or_default(),
                        path: at.path.clone(),
                        old: at.old,
                        to: at.to.clone(),
                        link: at.link.clone(),
                    });
                    plan.len() - 1
                }
            };
            if plan[pos].link.is_none() {
                plan[pos].link = at.link.clone();
            }
            plan[pos].new = change(&plan[pos].new).map_err(|e| format!("{path}: {e}"))?;
        }
    }
    let mut said = Vec::new();
    for write in plan {
        if write.old.as_ref() == Some(&write.new) {
            said.push((SAME, write.path));
            continue;
        }
        let verb = match (write.old.is_some(), dry) {
            (true, false) => "updated",
            (false, false) => "created",
            (true, true) => "would update",
            (false, true) => "would create",
        };
        if !dry {
            let path = write.to.clone();
            std::fs::create_dir_all(path.parent().expect("below the root"))?;
            // Whole or not at all.
            let part = path.with_extension("sci-part");
            std::fs::write(&part, &write.new)?;
            std::fs::rename(&part, &path)?;
        }
        if let Some(link) = &write.link {
            let line = format!("{link}: written there");
            if !extra.contains(&line) {
                extra.push(line);
            }
        }
        said.push((verb, write.path));
    }
    let written = said.iter().any(|(verb, _)| *verb != SAME);
    let asks = written && clients.iter().any(|c| matches!(c, Client::Codex | Client::Antigravity | Client::Muse));
    Ok(Done { files: said, said: extra, note: asks.then_some("Codex, Muse Code and the Antigravity app use what a project brings only once you trust it: open it there and accept.") })
}

/// One file undone: relative path, its change. The text after, or `None`
/// when the file held only what sci wrote and is taken out.
struct Undo {
    path: String,
    old: String,
    new: Option<String>,
    to: PathBuf,
    link: Option<String>,
}

type Take = Box<dyn Fn(&str) -> Result<Option<String>, AnyError>>;

/// Take out what [`run`] put in, for these clients or all of them: every
/// file is planned before any is written, so a refusal writes nothing, and
/// what is not sci's stays as it is.
pub fn remove(root: &Path, clients: &[Client], dry: bool) -> Result<Done, AnyError> {
    let clients: &[Client] = if clients.is_empty() { &Client::ALL } else { clients };
    let mut plan: Vec<Undo> = Vec::new();
    // Two clients may share a file (AGENTS.md, .mcp.json): one that stays keeps it.
    // It stays when a file of its own still holds what sci wrote.
    let shared = |path: &str| Client::ALL.iter().filter(|c| takes(**c).iter().any(|(p, _)| p == path)).count() > 1;
    let mut kept: Vec<String> = Vec::new();
    for other in Client::ALL.iter().filter(|c| !clients.contains(c)) {
        let stays = takes(*other).iter().filter(|(path, _)| !shared(path)).any(|(path, take)| {
            match existing(root, path) {
                Ok(Found::At(at)) => at.old.as_ref().is_some_and(|old| take(old).is_ok_and(|new| new.as_ref() != Some(old))),
                _ => false,
            }
        });
        if stays {
            for (path, _) in takes(*other) {
                // Kept by the file it comes to, link or not.
                let kept_path = match existing(root, &path) {
                    Ok(Found::At(at)) => at.path,
                    _ => path,
                };
                if !kept.contains(&kept_path) {
                    kept.push(kept_path);
                }
            }
        }
    }
    let mut extra: Vec<String> = Vec::new();
    for client in clients {
        for (path, take) in takes(*client) {
            let at = match existing(root, &path)? {
                Found::Outside(line) => {
                    if !extra.contains(&line) {
                        extra.push(line);
                    }
                    continue;
                }
                Found::At(at) => at,
            };
            if kept.contains(&at.path) || kept.contains(&path) || plan.iter().any(|u| u.path == at.path) {
                continue;
            }
            let Some(old) = at.old else { continue };
            let new = take(&old).map_err(|e| format!("{path}: {e}"))?;
            plan.push(Undo { path: at.path, old, new, to: at.to, link: at.link });
        }
    }
    let mut said = Vec::new();
    let mut folders: Vec<PathBuf> = Vec::new();
    for undo in plan {
        if undo.new.as_ref() == Some(&undo.old) {
            said.push((SAME, undo.path));
            continue;
        }
        let verb = match (undo.new.is_some(), dry) {
            (true, false) => "updated",
            (false, false) => "removed",
            (true, true) => "would update",
            (false, true) => "would remove",
        };
        let path = undo.to.clone();
        if !dry {
            match &undo.new {
                Some(text) => {
                    let part = path.with_extension("sci-part");
                    std::fs::write(&part, text)?;
                    std::fs::rename(&part, &path)?;
                }
                None => {
                    std::fs::remove_file(&path)?;
                    let mut up = Path::new(&undo.path).parent();
                    while let Some(folder) = up.filter(|f| !f.as_os_str().is_empty()) {
                        folders.push(root.join(folder));
                        up = folder.parent();
                    }
                }
            }
        }
        if let Some(link) = &undo.link {
            let line = format!("{link}: written there");
            if !extra.contains(&line) {
                extra.push(line);
            }
        }
        said.push((verb, undo.path));
    }
    if !dry {
        folders.sort_by_key(|p| p.components().count());
        folders.reverse();
        folders.dedup();
        // Only a folder left empty goes: a full one is refused by itself.
        for folder in folders {
            let _ = std::fs::remove_dir(&folder);
        }
    }
    let took = said.iter().any(|(verb, _)| *verb != SAME);
    Ok(Done { files: said, said: extra, note: if took { None } else { Some("nothing to take out") } })
}

/// The same files as [`files`], undone.
fn takes(client: Client) -> Vec<(String, Take)> {
    let json_undo = |path: &str, change: fn(&mut Map<String, Value>) -> Result<(), AnyError>| {
        let undo: Take = Box::new(move |old| without_json(old, change));
        (path.to_owned(), undo)
    };
    let plain = |path: &str, take: fn(&str) -> Result<Option<String>, AnyError>| {
        let undo: Take = Box::new(take);
        (path.to_owned(), undo)
    };
    let words = |path: &str| plain(path, without_instructions);
    match client {
        Client::Claude => vec![
            json_undo(".mcp.json", without_mcp),
            json_undo(".claude/settings.json", without_hooks),
            words("CLAUDE.md"),
        ],
        Client::Cursor => vec![
            json_undo(".cursor/mcp.json", without_mcp),
            json_undo(".cursor/hooks.json", without_cursor_hooks),
            words("AGENTS.md"),
        ],
        Client::Opencode => vec![
            json_undo("opencode.json", without_mcp_local),
            plain(".opencode/plugins/sci.js", without_plugin),
            words("AGENTS.md"),
        ],
        Client::Antigravity => vec![
            json_undo(".agents/mcp_config.json", without_mcp),
            json_undo(".agents/hooks.json", without_antigravity),
            words("AGENTS.md"),
        ],
        Client::Muse => vec![
            json_undo(".mcp.json", without_mcp),
            json_undo(".muse/hooks.json", without_hooks),
            words("AGENTS.md"),
        ],
        Client::Codex => vec![
            plain(".codex/config.toml", without_codex),
            json_undo(".codex/hooks.json", without_hooks),
            words("AGENTS.md"),
        ],
    }
}

fn on_prompt() -> Value {
    json!({"hooks": [{"type": "command", "command": "sci hook", "timeout": 20}]})
}

type Change = Box<dyn Fn(&str) -> Result<String, AnyError>>;

fn files(client: Client) -> Vec<(String, Change)> {
    let json_file = |path: &str, change: fn(&mut Map<String, Value>) -> Result<(), AnyError>| {
        let edit: Change = Box::new(move |old| edit_json(old, change));
        (path.to_owned(), edit)
    };
    let words = |path: &str| {
        let edit: Change = Box::new(|old| Ok(instructions(old)));
        (path.to_owned(), edit)
    };
    match client {
        Client::Claude => vec![
            json_file(".mcp.json", |o| {
                server(o, "mcpServers", json!({"command": "sci", "args": ["mcp"]}))
            }),
            json_file(".claude/settings.json", |o| {
                // Read before anything is asked.
                hook(o, "SessionStart", on_prompt())?;
                hook(
                    o,
                    "PreToolUse",
                    json!({
                        "matcher": "Edit|Write|MultiEdit",
                        "hooks": [{"type": "command", "command": "sci hook", "timeout": 20}]
                    }),
                )?;
                hook(o, "UserPromptSubmit", on_prompt())?;
                hook(o, "Stop", on_prompt())
            }),
            words("CLAUDE.md"),
        ],
        Client::Cursor => vec![
            json_file(".cursor/mcp.json", |o| {
                server(o, "mcpServers", json!({"command": "sci", "args": ["mcp"]}))
            }),
            json_file(".cursor/hooks.json", |o| {
                o.entry("version").or_insert(json!(1));
                hook(
                    o,
                    "preToolUse",
                    json!({"matcher": "Write", "command": "sci hook cursor"}),
                )?;
                hook(o, "stop", json!({"command": "sci hook cursor"}))
            }),
            words("AGENTS.md"),
        ],
        Client::Opencode => vec![
            json_file("opencode.json", |o| {
                server(
                    o,
                    "mcp",
                    json!({"type": "local", "command": ["sci", "mcp"], "enabled": true}),
                )
            }),
            (
                ".opencode/plugins/sci.js".into(),
                Box::new(|_| Ok(PLUGIN.into())),
            ),
            words("AGENTS.md"),
        ],
        Client::Antigravity => vec![
            json_file(".agents/mcp_config.json", |o| {
                // Without `eager`, the model sees the server and not its tools.
                let tools: Map<String, Value> = crate::Tool::ALL.iter().map(|t| (t.name().to_owned(), json!({"eager": true}))).collect();
                server(o, "mcpServers", json!({"command": "sci", "args": ["mcp"], "tools": tools}))
            }),
            json_file(".agents/hooks.json", |o| {
                let ours = || json!({"type": "command", "command": "sci hook antigravity", "timeout": 20});
                o.insert(
                    "sci".into(),
                    json!({
                        "PreInvocation": [ours()],
                        "PreToolUse": [{"matcher": "write_file|edit_file", "hooks": [ours()]}],
                        "Stop": [ours()],
                    }),
                );
                Ok(())
            }),
            words("AGENTS.md"),
        ],
        Client::Muse => vec![
            json_file(".mcp.json", |o| {
                server(o, "mcpServers", json!({"command": "sci", "args": ["mcp"]}))
            }),
            json_file(".muse/hooks.json", |o| {
                hook(o, "SessionStart", on_prompt())?;
                hook(
                    o,
                    "PreToolUse",
                    json!({
                        "matcher": "write_file|edit_file|apply_patch",
                        "hooks": [{"type": "command", "command": "sci hook", "timeout": 20}]
                    }),
                )?;
                hook(o, "UserPromptSubmit", on_prompt())?;
                hook(o, "Stop", on_prompt())
            }),
            words("AGENTS.md"),
        ],
        Client::Codex => vec![
            (".codex/config.toml".into(), Box::new(codex)),
            json_file(".codex/hooks.json", |o| {
                hook(
                    o,
                    "PreToolUse",
                    json!({
                        "matcher": "^apply_patch$",
                        "hooks": [{"type": "command", "command": "sci hook", "timeout": 20}]
                    }),
                )?;
                hook(o, "UserPromptSubmit", on_prompt())?;
                hook(o, "Stop", on_prompt())
            }),
            words("AGENTS.md"),
        ],
    }
}

/// One piece of a path being followed: a name, or one step up.
enum Part {
    Name(std::ffi::OsString),
    Up,
}

/// A file of the project, reached at `to`; `path` is it below the root,
/// and `link` says so when a link was followed to get there.
struct At {
    to: PathBuf,
    path: String,
    link: Option<String>,
    old: Option<String>,
}

/// Where a file of the project is: at its file, or out of the project,
/// with the line that says it was left alone.
enum Found {
    At(At),
    Outside(String),
}

/// The text of a file inside the project. A link whose file stays in the
/// project is followed to that file; a link out of it is left alone, so
/// that nothing is written elsewhere.
fn existing(root: &Path, relative: &str) -> Result<Found, AnyError> {
    let base = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut pending: VecDeque<Part> = VecDeque::new();
    for part in Path::new(relative).components() {
        let Component::Normal(name) = part else {
            return Err(format!("{relative}: not a path of the project").into());
        };
        pending.push_back(Part::Name(name.to_os_string()));
    }
    let mut at = base.clone();
    let mut linked = false;
    let mut hops = 0;
    while let Some(part) = pending.pop_front() {
        match part {
            Part::Up => {
                at.pop();
            }
            Part::Name(name) => {
                let next = at.join(&name);
                match std::fs::symlink_metadata(&next) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        hops += 1;
                        if hops > 40 {
                            return Err(format!("{}: is a symbolic link, left alone", next.display()).into());
                        }
                        linked = true;
                        let target = std::fs::read_link(&next)?;
                        let mut front: VecDeque<Part> = VecDeque::new();
                        if target.is_absolute() {
                            at = PathBuf::from("/");
                        }
                        for piece in target.components() {
                            match piece {
                                Component::Normal(word) => front.push_back(Part::Name(word.to_os_string())),
                                Component::ParentDir => front.push_back(Part::Up),
                                _ => {}
                            }
                        }
                        front.append(&mut pending);
                        pending = front;
                    }
                    Ok(_) => {
                        at = next;
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => {
                        // Below a missing folder everything is missing too.
                        at = next;
                        while let Some(rest) = pending.pop_front() {
                            match rest {
                                Part::Name(word) => at.push(word),
                                Part::Up => {
                                    at.pop();
                                }
                            }
                        }
                        break;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
    if !at.starts_with(&base) {
        return Ok(Found::Outside(format!("{relative} is a link to {}: left alone", at.display())));
    }
    let path = at
        .strip_prefix(&base)
        .map(|below| below.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
        .unwrap_or_else(|_| relative.to_owned());
    let old = match std::fs::read_to_string(&at) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let link = linked.then(|| format!("{relative} is a link to {path}"));
    Ok(Found::At(At { to: at, path, link, old }))
}

fn edit_json(
    old: &str,
    change: fn(&mut Map<String, Value>) -> Result<(), AnyError>,
) -> Result<String, AnyError> {
    let mut value: Value = if old.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(old).map_err(|e| format!("not plain JSON ({e}); add sci by hand"))?
    };
    let before = value.clone();
    change(value.as_object_mut().ok_or("not a JSON object")?)?;
    // Untouched: keep the author's own layout.
    if value == before {
        return Ok(old.to_owned());
    }
    Ok(serde_json::to_string_pretty(&value)? + "\n")
}

fn server(all: &mut Map<String, Value>, section: &str, ours: Value) -> Result<(), AnyError> {
    let group = all.entry(section).or_insert_with(|| json!({}));
    let group = group
        .as_object_mut()
        .ok_or_else(|| format!("{section:?} is not an object"))?;
    if let Some(theirs) = group.get("sci") {
        // Ours from an earlier version: brought up to date. Anything else stays.
        let program = theirs["command"]
            .as_str()
            .or_else(|| theirs["command"][0].as_str());
        if program != Some("sci") {
            return Err("another server is already named \"sci\"".into());
        }
    }
    group.insert("sci".into(), ours);
    Ok(())
}

/// Whether a hook entry is the one `sci hook` writes.
fn sci_command(w: &Value) -> bool {
    w["command"].as_str().is_some_and(|c| c == "sci hook" || c.starts_with("sci hook "))
}

fn hook(all: &mut Map<String, Value>, event: &str, ours: Value) -> Result<(), AnyError> {
    let hooks = all.entry("hooks").or_insert_with(|| json!({}));
    let list = hooks
        .as_object_mut()
        .ok_or("\"hooks\" is not an object")?
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("{event:?} is not a list"))?;
    let mine = |v: &Value| sci_command(v) || v["hooks"].as_array().is_some_and(|hooks| hooks.iter().any(|w| sci_command(w)));
    let ours_matcher = ours["matcher"].as_str().map(str::to_owned);
    let same = |v: &Value| v["matcher"].as_str() == ours_matcher.as_deref();
    let shared = |v: &Value| v["hooks"].as_array().is_some_and(|hooks| hooks.len() > 1);
    // A group shared with the author's hooks keeps them: only the sci entry
    // inside it is brought up to date, in its place.
    if let Some(at) = list.iter().position(|v| mine(v) && same(v)) {
        if let Some(inner) = ours["hooks"].as_array().and_then(|hooks| hooks.first()).cloned() {
            let mut shaped = false;
            if let Some(hooks) = list[at].get_mut("hooks").and_then(Value::as_array_mut) {
                shaped = true;
                if let Some(slot) = hooks.iter_mut().find(|w| sci_command(w)) {
                    *slot = inner;
                }
            }
            if !shaped {
                list[at] = ours.clone();
            }
        } else if list[at].get("hooks").is_none() {
            list[at] = ours.clone();
        }
        return Ok(());
    }
    // Ours under another matcher: a lone entry takes the new matcher; a
    // shared group keeps the author's, and ours is added beside it.
    let lone = list.iter().position(|v| mine(v) && !shared(v));
    match lone {
        Some(at) => list[at] = ours,
        None => list.push(ours),
    }
    Ok(())
}

/// What a JSON file becomes without sci's entry in it, or `None` when
/// nothing else is left in it. Untouched: the author's own layout.
fn without_json(
    old: &str,
    change: fn(&mut Map<String, Value>) -> Result<(), AnyError>,
) -> Result<Option<String>, AnyError> {
    if old.trim().is_empty() {
        return Ok(Some(old.to_owned()));
    }
    let mut value: Value = serde_json::from_str(old).map_err(|e| format!("not plain JSON ({e})"))?;
    let before = value.clone();
    change(value.as_object_mut().ok_or("not a JSON object")?)?;
    if value == before {
        return Ok(Some(old.to_owned()));
    }
    if value.as_object().is_some_and(Map::is_empty) {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string_pretty(&value)? + "\n"))
}

fn without_server(all: &mut Map<String, Value>, section: &str) -> Result<(), AnyError> {
    let prune = {
        let Some(group) = all.get_mut(section) else { return Ok(()) };
        let group = group
            .as_object_mut()
            .ok_or_else(|| format!("{section:?} is not an object"))?;
        let mut gone = false;
        if let Some(theirs) = group.get("sci") {
            let program = theirs["command"]
                .as_str()
                .or_else(|| theirs["command"][0].as_str());
            if program == Some("sci") {
                group.remove("sci");
                gone = true;
            }
        }
        gone && group.is_empty()
    };
    if prune {
        all.remove(section);
    }
    Ok(())
}

fn without_mcp(all: &mut Map<String, Value>) -> Result<(), AnyError> {
    without_server(all, "mcpServers")
}

fn without_mcp_local(all: &mut Map<String, Value>) -> Result<(), AnyError> {
    without_server(all, "mcp")
}

fn without_antigravity(all: &mut Map<String, Value>) -> Result<(), AnyError> {
    all.remove("sci");
    Ok(())
}

/// Sci's hooks taken out of every event: a group that holds the author's
/// hooks keeps them, without the sci entry in its place.
fn without_hooks(all: &mut Map<String, Value>) -> Result<(), AnyError> {
    let prune = {
        let Some(hooks) = all.get_mut("hooks") else { return Ok(()) };
        let hooks = hooks.as_object_mut().ok_or("\"hooks\" is not an object")?;
        let mut changed = false;
        let mut empty: Vec<String> = Vec::new();
        for (event, list) in hooks.iter_mut() {
            let list = list.as_array_mut().ok_or_else(|| format!("{event:?} is not a list"))?;
            let mut kept: Vec<Value> = Vec::new();
            let mut took = false;
            for mut entry in list.drain(..) {
                if entry.as_object().is_none() {
                    return Err(format!("{event:?} is not a list of objects").into());
                }
                if sci_command(&entry) {
                    took = true;
                    continue;
                }
                if let Some(group) = entry.get_mut("hooks") {
                    let inner = group.as_array_mut().ok_or_else(|| format!("{event:?} is not a list of objects"))?;
                    let before = inner.len();
                    inner.retain(|w| !sci_command(w));
                    if inner.len() != before {
                        took = true;
                    }
                    if inner.is_empty() && inner.len() != before {
                        continue;
                    }
                }
                kept.push(entry);
            }
            changed |= took;
            if took && kept.is_empty() {
                empty.push(event.clone());
            }
            *list = kept;
        }
        for event in empty {
            hooks.remove(&event);
        }
        changed && hooks.is_empty()
    };
    if prune {
        all.remove("hooks");
    }
    Ok(())
}

/// Cursor writes `version` beside its hooks: alone, it is sci's too.
fn without_cursor_hooks(all: &mut Map<String, Value>) -> Result<(), AnyError> {
    without_hooks(all)?;
    if all.len() == 1 && all.get("version") == Some(&json!(1)) {
        all.remove("version");
    }
    Ok(())
}

/// The plugin file, when it is still the one `sci init` wrote.
fn without_plugin(old: &str) -> Result<Option<String>, AnyError> {
    Ok(if old == PLUGIN { None } else { Some(old.to_owned()) })
}

/// The marked block taken out, with the blank line `init` put before it
/// when it stands alone at the end. A block whose end mark is missing is
/// refused, never guessed: an opening mark of the author's own, with a
/// whole block after it, keeps its place.
fn without_instructions(old: &str) -> Result<Option<String>, AnyError> {
    let mut from = 0;
    let mut seen = false;
    while let Some(rel) = old[from..].find(OPEN) {
        seen = true;
        let open = from + rel;
        let after = open + OPEN.len();
        let Some(rel) = old[after..].find(CLOSE) else { break };
        let close = after + rel;
        if old[after..close].contains(OPEN) {
            from = after;
            continue;
        }
        let rest = old[close + CLOSE.len()..].strip_prefix('\n').unwrap_or(&old[close + CLOSE.len()..]);
        let mut out = format!("{}{rest}", &old[..open]);
        if rest.is_empty() && out.ends_with("\n\n") {
            out.pop();
        }
        if out.trim().is_empty() {
            return Ok(None);
        }
        return Ok(Some(out));
    }
    if seen {
        return Err("the sci block is not closed".into());
    }
    Ok(Some(old.to_owned()))
}

/// Whether the line is the `[mcp_servers.sci]` header `init` appends.
fn sci_section(line: &str) -> bool {
    let toks = toml_tokens(line);
    if toks.first() != Some(&Tok::Mark('[')) || toks.get(1) == Some(&Tok::Mark('[')) {
        return false;
    }
    let mut at = 1;
    let key = toml_key(&toks, &mut at);
    key.len() == 2 && key[0] == "mcp_servers" && key[1] == "sci" && toks.get(at) == Some(&Tok::Mark(']'))
}

/// `[mcp_servers.sci]` with `command = "sci"` taken out, with the blank
/// line `init` put before it. Another server of that name stays.
fn without_codex(old: &str) -> Result<Option<String>, AnyError> {
    let lines: Vec<&str> = old.split_inclusive('\n').collect();
    for (at, line) in lines.iter().enumerate() {
        if !sci_section(line) {
            continue;
        }
        let mut end = at + 1;
        let mut ours = false;
        while end < lines.len() && !sci_section(lines[end]) && !lines[end].trim_start().starts_with('[') {
            let toks = toml_tokens(lines[end]);
            if matches!(&toks[..], [Tok::Word(k), Tok::Mark('='), Tok::Word(v), ..] if k.as_str() == "command" && v.as_str() == "sci") {
                ours = true;
            }
            end += 1;
        }
        if !ours {
            return Ok(Some(old.to_owned()));
        }
        let mut out: String = lines[..at].concat();
        if out.ends_with("\n\n") {
            out.pop();
        }
        out.push_str(&lines[end..].concat());
        if out.trim().is_empty() {
            return Ok(None);
        }
        return Ok(Some(out));
    }
    Ok(Some(old.to_owned()))
}

/// One piece of a TOML text: a word or quoted key, one mark, or a line end.
/// Comments are gone and a quoted text is one word, so look-alikes inside
/// them are never taken for keys.
#[derive(PartialEq)]
enum Tok {
    Word(String),
    Mark(char),
    Line,
}

fn toml_tokens(old: &str) -> Vec<Tok> {
    let chars: Vec<char> = old.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '\n' => {
                out.push(Tok::Line);
                at += 1;
            }
            ' ' | '\t' | '\r' | '\u{feff}' => at += 1,
            '#' => {
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            }
            '[' | ']' | '{' | '}' | '=' | '.' | ',' => {
                out.push(Tok::Mark(chars[at]));
                at += 1;
            }
            '"' | '\'' => {
                let (word, next) = toml_string(&chars, at);
                out.push(Tok::Word(word));
                at = next;
            }
            _ => {
                let start = at;
                while at < chars.len() && !matches!(chars[at], ' ' | '\t' | '\r' | '\n' | '#' | '[' | ']' | '{' | '}' | '=' | '.' | ',' | '"' | '\'' | '\u{feff}') {
                    at += 1;
                }
                out.push(Tok::Word(chars[start..at].iter().collect()));
            }
        }
    }
    out
}

/// A quoted text at `at`: its words, and where the next piece starts. A
/// three-quote text holds whole lines, and only that it ends matters here.
fn toml_string(chars: &[char], at: usize) -> (String, usize) {
    let quote = chars[at];
    let multi = chars.get(at + 1) == Some(&quote) && chars.get(at + 2) == Some(&quote);
    if multi {
        let mut next = at + 3;
        while next < chars.len() {
            if chars[next] == quote && chars.get(next + 1) == Some(&quote) && chars.get(next + 2) == Some(&quote) {
                return (String::new(), next + 3);
            }
            if quote == '"' && chars[next] == '\\' {
                next += 2;
            } else {
                next += 1;
            }
        }
        return (String::new(), next);
    }
    let mut text = String::new();
    let mut next = at + 1;
    while next < chars.len() {
        let c = chars[next];
        if c == quote {
            return (text, next + 1);
        }
        if c == '\n' {
            return (text, next);
        }
        if quote == '"' && c == '\\' {
            next += 1;
            if next >= chars.len() {
                break;
            }
            let escaped = chars[next];
            match escaped {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                'r' => text.push('\r'),
                'b' => text.push('\u{8}'),
                'f' => text.push('\u{c}'),
                'u' | 'U' => {
                    let count = if escaped == 'u' { 4 } else { 8 };
                    let hex: String = chars.iter().skip(next + 1).take(count).collect();
                    if let Some(mark) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        text.push(mark);
                    }
                    next += count;
                }
                other => text.push(other),
            }
            next += 1;
            continue;
        }
        text.push(c);
        next += 1;
    }
    (text, next)
}

/// The dotted key at `at`: bare or quoted pieces joined by dots.
fn toml_key(toks: &[Tok], at: &mut usize) -> Vec<String> {
    let mut keys = Vec::new();
    loop {
        match toks.get(*at) {
            Some(Tok::Word(word)) => {
                keys.push(word.clone());
                *at += 1;
            }
            _ => break,
        }
        if toks.get(*at) == Some(&Tok::Mark('.')) {
            *at += 1;
        } else {
            break;
        }
    }
    keys
}

/// Skips one value. In an inline table it also ends at the comma or closing
/// brace that ends the pair; brackets inside it are skipped as a whole.
fn toml_value(toks: &[Tok], at: &mut usize, inline: bool) {
    let mut depth: usize = 0;
    while let Some(tok) = toks.get(*at) {
        if depth == 0 && matches!(tok, Tok::Line) {
            if !inline {
                *at += 1;
            }
            return;
        }
        if inline && depth == 0 && matches!(tok, Tok::Mark(',') | Tok::Mark('}')) {
            return;
        }
        match tok {
            Tok::Mark('[' | '{') => depth += 1,
            Tok::Mark(']' | '}') => depth = depth.saturating_sub(1),
            _ => {}
        }
        *at += 1;
    }
}

/// Whether `sci` is already under `mcp_servers`, in any of its forms, and
/// whether `mcp_servers` itself is an inline table without it.
fn codex_sci(old: &str) -> (bool, bool) {
    let toks = toml_tokens(old);
    let mut at = 0;
    let mut section: Vec<String> = Vec::new();
    let mut inline = false;
    while at < toks.len() {
        if matches!(toks.get(at), Some(Tok::Line)) {
            at += 1;
            continue;
        }
        if matches!(toks.get(at), Some(Tok::Mark('['))) {
            at += 1;
            if matches!(toks.get(at), Some(Tok::Mark('['))) {
                at += 1;
            }
            section = toml_key(&toks, &mut at);
            if section.first().map(String::as_str) == Some("mcp_servers") && section.get(1).map(String::as_str) == Some("sci") {
                return (true, inline);
            }
            toml_value(&toks, &mut at, false);
            continue;
        }
        let mut full = section.clone();
        let key = toml_key(&toks, &mut at);
        if key.is_empty() {
            at += 1;
            continue;
        }
        if !matches!(toks.get(at), Some(Tok::Mark('='))) {
            toml_value(&toks, &mut at, false);
            continue;
        }
        at += 1;
        full.extend(key);
        if full.first().map(String::as_str) == Some("mcp_servers") && full.get(1).map(String::as_str) == Some("sci") {
            return (true, inline);
        }
        if full.len() == 1 && full[0] == "mcp_servers" && matches!(toks.get(at), Some(Tok::Mark('{'))) {
            at += 1;
            loop {
                while matches!(toks.get(at), Some(Tok::Mark(',')) | Some(Tok::Line)) {
                    at += 1;
                }
                if matches!(toks.get(at), Some(Tok::Mark('}'))) {
                    at += 1;
                    break;
                }
                if at >= toks.len() {
                    break;
                }
                let inner = toml_key(&toks, &mut at);
                if inner.first().map(String::as_str) == Some("sci") {
                    return (true, inline);
                }
                if matches!(toks.get(at), Some(Tok::Mark('='))) {
                    at += 1;
                    toml_value(&toks, &mut at, true);
                } else {
                    at += 1;
                }
            }
            inline = true;
            toml_value(&toks, &mut at, false);
            continue;
        }
        toml_value(&toks, &mut at, false);
    }
    (false, inline)
}

/// Appended as text: comments and layout of the file are kept.
fn codex(old: &str) -> Result<String, AnyError> {
    let (there, inline) = codex_sci(old);
    if there {
        return Ok(old.to_owned());
    }
    if inline {
        return Err("mcp_servers is an inline table; add `sci = { command = \"sci\", args = [\"mcp\"] }` inside it by hand".into());
    }
    let gap = if old.is_empty() || old.ends_with("\n\n") {
        ""
    } else if old.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    Ok(format!(
        "{old}{gap}[mcp_servers.sci]\ncommand = \"sci\"\nargs = [\"mcp\"]\n"
    ))
}

fn instructions(old: &str) -> String {
    let ours = format!("{OPEN}\n{LINE}\n{CLOSE}\n");
    // The block to replace ends at the first closing mark with no other
    // opening mark between: an opening mark without its own closing mark
    // is the author's text, and what follows it stays.
    let mut from = 0;
    while let Some(rel) = old[from..].find(OPEN) {
        let open = from + rel;
        let after = open + OPEN.len();
        let Some(rel) = old[after..].find(CLOSE) else { break };
        let close = after + rel;
        if old[after..close].contains(OPEN) {
            from = after;
            continue;
        }
        let rest = old[close + CLOSE.len()..].trim_start_matches('\n');
        let gap = if rest.is_empty() { "" } else { "\n" };
        return format!("{}{ours}{gap}{rest}", &old[..open]);
    }
    if old.trim().is_empty() {
        return ours;
    }
    format!("{}\n\n{ours}", old.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn it_adds_to_what_is_there_and_is_silent_the_second_time() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        fs::create_dir_all(at(".claude")).unwrap();
        fs::write(
            at(".claude/settings.json"),
            r#"{"permissions":{"allow":["Bash(ls)"]},"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"mine"}]}]}}"#,
        )
        .unwrap();
        fs::write(at("CLAUDE.md"), "# Rules\n\nBe kind.\n").unwrap();
        // What v3 wrote.
        fs::write(at(".mcp.json"), r#"{"mcpServers":{"sci":{"command":"sci","args":["mcp","serve"],"env":{"SCI_DEPTH":"1"}},"other":{"command":"x"}}}"#).unwrap();
        fs::write(at("AGENTS.md"), "").unwrap();
        run(dir.path(), &Client::ALL, false).unwrap();
        let read = |p: &str| fs::read_to_string(at(p)).unwrap();
        let settings: Value = serde_json::from_str(&read(".claude/settings.json")).unwrap();
        assert_eq!(settings["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        let servers: Value = serde_json::from_str(&read(".mcp.json")).unwrap();
        assert_eq!(
            servers["mcpServers"]["sci"],
            json!({"command": "sci", "args": ["mcp"]})
        );
        assert_eq!(servers["mcpServers"]["other"]["command"], "x");
        assert!(read("CLAUDE.md").starts_with("# Rules\n\nBe kind.\n\n<!-- sci -->"));
        assert_eq!(read("AGENTS.md").matches(OPEN).count(), 1);
        assert!(read(".codex/config.toml").contains("[mcp_servers.sci]"));
        let muse: Value = serde_json::from_str(&read(".muse/hooks.json")).unwrap();
        assert_eq!(muse["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "sci hook");
        let again = run(dir.path(), &Client::ALL, false).unwrap();
        assert!(
            again.files.iter().all(|f| f.0 == SAME) && again.lines()[0].starts_with("unchanged  "),
            "{again:?}"
        );
    }

    #[test]
    fn a_refusal_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencode.json"), "{ // comment\n}").unwrap();
        assert!(run(dir.path(), &[Client::Claude, Client::Opencode], false).is_err());
        assert!(!dir.path().join("CLAUDE.md").exists());
        #[cfg(unix)]
        {
            // A folder link out of the project is left alone; the rest is done.
            std::os::unix::fs::symlink("/tmp", dir.path().join(".cursor")).unwrap();
            let said = run(dir.path(), &[Client::Cursor], false).unwrap();
            assert!(said.lines().iter().any(|l| l.contains("left alone")), "{said:?}");
            assert!(fs::read_to_string(dir.path().join("AGENTS.md")).unwrap().contains(OPEN));
        }
        let said = run(dir.path(), &[Client::Claude], true).unwrap();
        assert!(said.lines().iter().all(|l| l.starts_with("would create    ")), "{said:?}");
        assert!(
            !dir.path().join("CLAUDE.md").exists(),
            "a dry run writes nothing"
        );
    }

    /// CLAUDE.md is a link to AGENTS.md: the rest is done, the file the
    /// link leads to is written once, and taking it out writes there too.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_of_the_project_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        fs::write(at("AGENTS.md"), "# Rules\n").unwrap();
        std::os::unix::fs::symlink("AGENTS.md", at("CLAUDE.md")).unwrap();
        let done = run(dir.path(), &[Client::Claude, Client::Codex], false).unwrap();
        assert!(at(".mcp.json").exists() && at(".claude/settings.json").exists(), "{done:?}");
        let words = fs::read_to_string(at("AGENTS.md")).unwrap();
        assert_eq!(words.matches(OPEN).count(), 1, "{words}");
        assert!(at("CLAUDE.md").symlink_metadata().unwrap().file_type().is_symlink());
        assert!(done.lines().iter().any(|l| l == "CLAUDE.md is a link to AGENTS.md: written there"), "{done:?}");
        remove(dir.path(), &[Client::Claude], false).unwrap();
        assert_eq!(fs::read_to_string(at("AGENTS.md")).unwrap(), words, "Codex keeps its block in the shared file");
    }

    /// CLAUDE.md is a link out of the project: it is left alone and said,
    /// and the rest is done all the same.
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let there = outside.path().join("SHARED.md");
        fs::write(&there, "# Outside\n").unwrap();
        std::os::unix::fs::symlink(&there, dir.path().join("CLAUDE.md")).unwrap();
        let done = run(dir.path(), &[Client::Claude], false).unwrap();
        assert!(dir.path().join(".mcp.json").exists() && dir.path().join(".claude/settings.json").exists(), "{done:?}");
        assert_eq!(fs::read_to_string(&there).unwrap(), "# Outside\n");
        assert!(dir.path().join("CLAUDE.md").symlink_metadata().unwrap().file_type().is_symlink());
        assert!(!dir.path().join("AGENTS.md").exists());
        assert!(done.lines().iter().any(|l| l.contains("is a link to") && l.ends_with(": left alone")), "{done:?}");
    }

    #[test]
    fn a_sci_already_named_in_any_form_is_left_alone() {
        for old in [
            "[mcp_servers]\nsci = { command = \"mine\", args = [\"custom\"] }\n",
            "[mcp_servers]\nsci.command = \"mine\"\n",
            "[mcp_servers]\n\"sci\" = { command = \"mine\" }\n",
            "mcp_servers.sci.command = \"mine\"\n",
            "mcp_servers = { sci = { command = \"mine\" } }\n",
            "[ \"mcp_servers\" . \"sci\" ]\ncommand = \"mine\"\n",
        ] {
            assert_eq!(codex(old).unwrap(), old, "{old}");
        }
        // Not there yet: the table is added, as before.
        assert!(codex("model = \"x\"\n").unwrap().contains("[mcp_servers.sci]"));
        assert!(codex("[mcp_servers.other]\ncommand = \"x\"\n").unwrap().contains("[mcp_servers.sci]"));
    }

    #[test]
    fn an_inline_mcp_servers_without_sci_is_refused() {
        let why = codex("mcp_servers = { other = { command = \"x\" } }\n").unwrap_err().to_string();
        assert!(why.contains("by hand") && why.contains("sci ="), "{why}");
    }

    #[test]
    fn an_opening_mark_without_its_close_is_the_authors_text() {
        let old = format!("text\n{OPEN}\nkeep me\nmore text\n");
        let once = instructions(&old);
        assert!(once.contains("keep me") && once.contains(LINE), "{once}");
        assert_eq!(instructions(&once), once);
        // A closed block is still replaced, and what is around it stays.
        let told = instructions(&format!("before\n{OPEN}\nstale\n{CLOSE}\nafter\n"));
        assert!(!told.contains("stale") && told.contains("before") && told.contains("after"), "{told}");
    }

    #[test]
    fn a_hook_shared_with_the_authors_is_seen_and_kept() {
        let ours = || json!({"matcher": "write_file|edit_file|apply_patch", "hooks": [{"type": "command", "command": "sci hook", "timeout": 20}]});
        let mut value: Value = serde_json::from_str(r#"{"hooks":{"PreToolUse":[{"matcher":"write_file|edit_file|apply_patch","hooks":[{"type":"command","command":"user-hook"},{"type":"command","command":"sci hook","timeout":20}]}]}}"#).unwrap();
        hook(value.as_object_mut().unwrap(), "PreToolUse", ours()).unwrap();
        let list = value["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(list.len(), 1, "{value}");
        assert_eq!(list[0]["hooks"].as_array().unwrap().len(), 2, "{value}");
        assert_eq!(list[0]["hooks"][0]["command"], "user-hook", "{value}");
        assert_eq!(list[0]["hooks"][1]["command"], "sci hook", "{value}");
        // Not there yet: ours is added beside the author's group.
        let mut value: Value = serde_json::from_str(r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"user-hook"}]}]}}"#).unwrap();
        hook(value.as_object_mut().unwrap(), "PreToolUse", ours()).unwrap();
        let list = value["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(list.len(), 2, "{value}");
        assert_eq!(list[1]["hooks"][0]["command"], "sci hook", "{value}");
    }

    fn left(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(at) = stack.pop() {
            for entry in fs::read_dir(&at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path.clone());
                }
                out.push(path.strip_prefix(root).unwrap().to_string_lossy().into_owned());
            }
        }
        out.sort();
        out
    }

    /// Taking out what `init` put in, for each agent, leaves an empty
    /// project empty; and a second time, there is nothing to take out.
    #[test]
    fn taking_out_what_init_put_in_leaves_nothing() {
        for client in Client::ALL {
            let dir = tempfile::tempdir().unwrap();
            run(dir.path(), &[client], false).unwrap();
            assert!(!left(dir.path()).is_empty(), "{}: init wrote nothing", client.name());
            let done = remove(dir.path(), &[client], false).unwrap();
            assert!(done.files.iter().all(|(verb, _)| verb.starts_with("removed")), "{}: {done:?}", client.name());
            assert_eq!(left(dir.path()), Vec::<String>::new(), "{}: left behind", client.name());
            let again = remove(dir.path(), &[client], false).unwrap();
            assert_eq!(again.note, Some("nothing to take out"), "{}: {again:?}", client.name());
            assert!(again.files.is_empty(), "{}: {again:?}", client.name());
        }
        // For all of them at once, as `sci init --remove` with no name does.
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &Client::ALL, false).unwrap();
        remove(dir.path(), &[], false).unwrap();
        assert_eq!(left(dir.path()), Vec::<String>::new());
    }

    /// What `init` adds to a file of the author's is taken out of it, and
    /// the file is as it was, for each agent.
    #[test]
    fn taking_out_what_init_put_in_keeps_the_authors_content() {
        let pretty = |value: Value| serde_json::to_string_pretty(&value).unwrap() + "\n";
        let words = "# Rules\n\nBe kind.\n";
        let cases: Vec<(Client, Vec<(String, String)>)> = vec![
            (Client::Claude, vec![
                (".mcp.json".into(), pretty(json!({"mcpServers": {"other": {"command": "other", "args": []}}}))),
                (".claude/settings.json".into(), pretty(json!({"permissions": {"allow": ["Bash(ls)"]}, "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "mine"}]}]}}))),
                ("CLAUDE.md".into(), words.into()),
            ]),
            (Client::Codex, vec![
                (".codex/config.toml".into(), "model = \"x\"\n".into()),
                (".codex/hooks.json".into(), pretty(json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]}}))),
                ("AGENTS.md".into(), words.into()),
            ]),
            (Client::Cursor, vec![
                (".cursor/mcp.json".into(), pretty(json!({"mcpServers": {"other": {"command": "other"}}}))),
                (".cursor/hooks.json".into(), pretty(json!({"version": 1, "hooks": {"stop": [{"command": "mine"}]}}))),
                ("AGENTS.md".into(), words.into()),
            ]),
            (Client::Opencode, vec![
                ("opencode.json".into(), pretty(json!({"mcp": {"other": {"type": "local", "command": ["other"], "enabled": true}}}))),
                ("AGENTS.md".into(), words.into()),
            ]),
            (Client::Antigravity, vec![
                (".agents/mcp_config.json".into(), pretty(json!({"mcpServers": {"other": {"command": "other"}}}))),
                (".agents/hooks.json".into(), pretty(json!({"mine": {"Stop": 1}}))),
                ("AGENTS.md".into(), words.into()),
            ]),
            (Client::Muse, vec![
                (".mcp.json".into(), pretty(json!({"mcpServers": {"other": {"command": "other"}}}))),
                (".muse/hooks.json".into(), pretty(json!({"hooks": {"UserPromptSubmit": [{"hooks": [{"type": "command", "command": "mine"}]}]}}))),
                ("AGENTS.md".into(), words.into()),
            ]),
        ];
        for (client, files) in cases {
            let dir = tempfile::tempdir().unwrap();
            for (path, text) in &files {
                let at = dir.path().join(path);
                fs::create_dir_all(at.parent().unwrap()).unwrap();
                fs::write(&at, text).unwrap();
            }
            run(dir.path(), &[client], false).unwrap();
            remove(dir.path(), &[client], false).unwrap();
            for (path, text) in &files {
                assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), *text, "{}: {path}", client.name());
            }
            let mut found = left(dir.path());
            found.retain(|p| dir.path().join(p).is_file());
            let mut wanted: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
            found.sort();
            wanted.sort();
            assert_eq!(found, wanted, "{}: other files left", client.name());
        }
    }

    #[test]
    fn a_refusal_in_taking_out_writes_nothing_and_a_dry_run_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &[Client::Claude], false).unwrap();
        let said = fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap().replace(CLOSE, "gone");
        fs::write(dir.path().join("CLAUDE.md"), &said).unwrap();
        let before: Vec<(String, String)> = left(dir.path()).iter().filter(|p| dir.path().join(p).is_file()).map(|p| (p.clone(), fs::read_to_string(dir.path().join(p)).unwrap())).collect();
        assert!(remove(dir.path(), &[Client::Claude], false).is_err());
        let after: Vec<(String, String)> = left(dir.path()).iter().filter(|p| dir.path().join(p).is_file()).map(|p| (p.clone(), fs::read_to_string(dir.path().join(p)).unwrap())).collect();
        assert_eq!(before, after, "a block without its end mark is refused before anything is written");
        // A file that is not what it should be is refused the same way.
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &[Client::Muse], false).unwrap();
        fs::write(dir.path().join(".muse/hooks.json"), "{oops").unwrap();
        let words = fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
        assert!(remove(dir.path(), &[Client::Muse], false).is_err());
        assert_eq!(fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(), words);
        // Refused the same way in a dry run.
        assert!(remove(dir.path(), &[Client::Muse], true).is_err());
        // A dry run shows the taking out and writes nothing.
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &[Client::Claude], false).unwrap();
        let shown = remove(dir.path(), &[Client::Claude], true).unwrap();
        assert!(shown.lines().iter().all(|l| l.starts_with("would remove") || l.starts_with("would update")), "{shown:?}");
        assert_eq!(shown.json(true)["files"][0]["change"], "removed", "{shown:?}");
        assert!(dir.path().join(".mcp.json").exists() && dir.path().join("CLAUDE.md").exists());
    }

    /// Muse Code goes, Claude Code stays: what both read stays too.
    #[test]
    fn a_file_shared_with_an_agent_that_stays_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &[Client::Claude, Client::Muse, Client::Cursor], false).unwrap();
        remove(dir.path(), &[Client::Muse], false).unwrap();
        assert!(!dir.path().join(".muse/hooks.json").exists());
        for kept in [".mcp.json", ".claude/settings.json", "AGENTS.md", ".cursor/hooks.json"] {
            assert!(dir.path().join(kept).exists(), "{kept}");
        }
        remove(dir.path(), &[], false).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
