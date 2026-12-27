//! `sci init`: tell the agents of this project about sci. Three things per
//! client: the tools (MCP), the hook that shows existing code before a copy is
//! written, and one line of instructions. Nothing outside the project is
//! touched, nothing already there is lost, and running it again changes nothing.
use serde_json::{json, Map, Value};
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
}

const OPEN: &str = "<!-- sci -->";
const CLOSE: &str = "<!-- /sci -->";
const LINE: &str = "Search this project for existing functions before writing code, and call them \
                    instead of writing them again: `sci find <what it should do>`. After your \
                    edits, run `sci check` and reuse what it reports.";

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
    pub const ALL: [Self; 5] = [Self::Claude, Self::Codex, Self::Cursor, Self::Opencode, Self::Antigravity];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Opencode => "opencode",
            Self::Antigravity => "antigravity",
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
        };
        here.iter().any(|p| root.join(p).exists())
            || std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| {
                    dir.join(program).is_file() || dir.join(format!("{program}.exe")).is_file()
                })
            })
    }
}

/// One file to write: relative path, text before, text after.
struct Write {
    path: String,
    old: Option<String>,
    new: String,
}

/// Every file is planned before any is written: a refusal leaves no half.
pub fn run(root: &Path, clients: &[Client], dry: bool) -> Result<Vec<String>, AnyError> {
    let found: Vec<Client>;
    let clients = if clients.is_empty() {
        found = Client::ALL.into_iter().filter(|c| c.used(root)).collect();
        if found.is_empty() {
            return Err(
                "no known agent here; name one: sci init claude|codex|cursor|opencode|antigravity".into(),
            );
        }
        &found[..]
    } else {
        clients
    };
    let mut plan: Vec<Write> = Vec::new();
    for client in clients {
        for (path, change) in files(*client) {
            // Two clients may share a file (AGENTS.md).
            let at = match plan.iter().position(|w| w.path == path) {
                Some(at) => at,
                None => {
                    let old = existing(root, &path)?;
                    plan.push(Write {
                        new: old.clone().unwrap_or_default(),
                        path: path.clone(),
                        old,
                    });
                    plan.len() - 1
                }
            };
            plan[at].new = change(&plan[at].new).map_err(|e| format!("{path}: {e}"))?;
        }
    }
    let mut said = Vec::new();
    for write in plan {
        if write.old.as_ref() == Some(&write.new) {
            said.push(format!("unchanged  {}", write.path));
            continue;
        }
        let verb = if write.old.is_some() {
            "updated"
        } else {
            "created"
        };
        said.push(format!("{verb}    {}", write.path));
        if !dry {
            let path = root.join(&write.path);
            std::fs::create_dir_all(path.parent().expect("below the root"))?;
            // Whole or not at all.
            let part = path.with_extension("sci-part");
            std::fs::write(&part, &write.new)?;
            std::fs::rename(&part, &path)?;
        }
    }
    let written = said.iter().any(|line| !line.starts_with("unchanged"));
    if written && clients.iter().any(|c| matches!(c, Client::Codex | Client::Antigravity)) {
        said.push("Codex and the Antigravity app use what a project brings only once you trust it: open it there and accept.".into());
    }
    Ok(said)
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
                hook(
                    o,
                    "PreToolUse",
                    json!({
                        "matcher": "Edit|Write|MultiEdit",
                        "hooks": [{"type": "command", "command": "sci hook", "timeout": 20}]
                    }),
                )?;
                hook(o, "UserPromptSubmit", on_prompt())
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
                )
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
                let tools: Map<String, Value> = sci_app::Tool::ALL.iter().map(|t| (t.name().to_owned(), json!({"eager": true}))).collect();
                server(o, "mcpServers", json!({"command": "sci", "args": ["mcp"], "tools": tools}))
            }),
            json_file(".agents/hooks.json", |o| {
                let ours = || json!({"type": "command", "command": "sci hook antigravity", "timeout": 20});
                o.insert(
                    "sci".into(),
                    json!({
                        "PreInvocation": [ours()],
                        "PreToolUse": [{"matcher": "write_file|edit_file", "hooks": [ours()]}],
                    }),
                );
                Ok(())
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
                hook(o, "UserPromptSubmit", on_prompt())
            }),
            words("AGENTS.md"),
        ],
    }
}

/// The text of a regular file inside the project; links are refused, so that
/// nothing is written elsewhere.
fn existing(root: &Path, relative: &str) -> Result<Option<String>, AnyError> {
    let mut at = PathBuf::from(root);
    for part in Path::new(relative).components() {
        let Component::Normal(name) = part else {
            return Err(format!("{relative}: not a path of the project").into());
        };
        at.push(name);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!("{}: is a symbolic link, left alone", at.display()).into());
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(std::fs::read_to_string(&at)?))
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

fn hook(all: &mut Map<String, Value>, event: &str, ours: Value) -> Result<(), AnyError> {
    let hooks = all.entry("hooks").or_insert_with(|| json!({}));
    let list = hooks
        .as_object_mut()
        .ok_or("\"hooks\" is not an object")?
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("{event:?} is not a list"))?;
    let mine = |v: &Value| {
        let command = v["command"]
            .as_str()
            .or_else(|| v["hooks"][0]["command"].as_str());
        command.is_some_and(|c| c == "sci hook" || c.starts_with("sci hook "))
    };
    match list.iter_mut().find(|v| mine(v)) {
        Some(old) => *old = ours,
        None => list.push(ours),
    }
    Ok(())
}

/// Appended as text: comments and layout of the file are kept.
fn codex(old: &str) -> Result<String, AnyError> {
    if old.lines().any(|l| l.trim() == "[mcp_servers.sci]") {
        return Ok(old.to_owned());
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
    if let (Some(from), Some(to)) = (old.find(OPEN), old.find(CLOSE)) {
        if from < to {
            let rest = old[to + CLOSE.len()..].trim_start_matches('\n');
            let gap = if rest.is_empty() { "" } else { "\n" };
            return format!("{}{ours}{gap}{rest}", &old[..from]);
        }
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
        let again = run(dir.path(), &Client::ALL, false).unwrap();
        assert!(
            again.iter().all(|l| l.starts_with("unchanged")),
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
            std::os::unix::fs::symlink("/tmp", dir.path().join(".cursor")).unwrap();
            assert!(run(dir.path(), &[Client::Cursor], false).is_err());
        }
        run(dir.path(), &[Client::Claude], true).unwrap();
        assert!(
            !dir.path().join("CLAUDE.md").exists(),
            "a dry run writes nothing"
        );
    }
}
