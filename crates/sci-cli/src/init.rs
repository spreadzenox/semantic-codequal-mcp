//! `sci init`: write the repository's SCI configuration (`.sci-gate.toml`)
//! and local agent client configuration, optionally installing a pre-commit
//! hook, then build the index so the first call of the agent answers at
//! once. Only files inside the repository root are ever written.

use crate::AnyError;
use serde_json::{json, Map, Value};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const POLICY_FILE: &str = ".sci-gate.toml";
const POLICY_TOML: &str = "\
# .sci-gate.toml
version = 1
mode = \"advisory\"
unknown = \"warn\"
include = [\"**/*.py\", \"**/*.ts\", \"**/*.tsx\", \"**/*.js\", \"**/*.jsx\", \"**/*.mjs\", \"**/*.cjs\", \"**/*.mts\", \"**/*.cts\", \"**/*.go\", \"**/*.rs\"]
exclude = [\"**/vendor/**\", \"**/.venv/**\", \"**/node_modules/**\", \"**/dist/**\", \"**/migrations/**\"]

[rules.duplicate_regression]
enabled = true
min_proof_level = \"P4_DEMONSTRATED\"
changed_only = true

[rules.resource_regression]
enabled = true
min_proof_level = \"P4_DEMONSTRATED\"
changed_only = true
";

const HOOK_MARKER: &str = "# SCI_HOOK_MARKER: sci-managed-hook v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Client {
    Claude,
    Codex,
    Cursor,
    Opencode,
}

impl Client {
    fn parse(value: &OsStr) -> Option<Self> {
        match value.to_str()? {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            "opencode" => Some(Self::Opencode),
            _ => None,
        }
    }

    fn config_path(self) -> &'static str {
        match self {
            Self::Claude => ".mcp.json",
            Self::Cursor => ".cursor/mcp.json",
            Self::Codex => ".codex/config.toml",
            Self::Opencode => "opencode.json",
        }
    }
}

struct Options {
    client: Client,
    hook: bool,
    dry_run: bool,
    /// Leave the index to a later `sci index` or to the agent.
    no_index: bool,
    /// Default depth of the server this client starts (`SCI_DEPTH`).
    depth: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChangeKind {
    Create,
    Update,
}

struct PlannedWrite {
    label: String,
    path: PathBuf,
    old: Option<Vec<u8>>,
    new: Vec<u8>,
    mode: Option<u32>,
    kind: ChangeKind,
}

/// Initialize SCI for the resolved repository root. `explicit_root` is set to
/// the resolved root only when `--repo-root` was passed explicitly, in which
/// case it is forwarded to client configs and the hook as separate arguments.
pub fn run(root: &Path, explicit_root: Option<&Path>, args: &[OsString]) -> Result<u8, AnyError> {
    if !root.is_dir() {
        return Err(format!("repository root {} is not a directory", root.display()).into());
    }
    let options = parse_args(args)?;
    let server_args = server_args(explicit_root)?;

    // Validate and plan every change before writing anything so a conflict or
    // unsafe target aborts the whole command without partial updates.
    let mut changes: Vec<PlannedWrite> = Vec::new();
    if let Some(change) = plan_policy(root)? {
        changes.push(change);
    }
    if let Some(change) = plan_client_config(root, options.client, &server_args, options.depth)? {
        changes.push(change);
    }
    if options.hook {
        if let Some(change) = plan_hook(root, explicit_root)? {
            changes.push(change);
        }
    }

    if options.dry_run {
        if changes.is_empty() {
            println!("sci init: no changes");
        } else {
            for (index, change) in changes.iter().enumerate() {
                if index > 0 {
                    println!();
                }
                print_diff(change);
            }
        }
        return Ok(0);
    }

    if changes.is_empty() {
        println!("sci init: no changes");
    }
    for change in &changes {
        atomic_write(&change.path, &change.new, change.mode)?;
        let verb = match change.kind {
            ChangeKind::Create => "created",
            ChangeKind::Update => "updated",
        };
        println!("sci init: {verb} {}", change.label);
    }
    if !options.no_index {
        index(root, options.depth);
    }
    Ok(0)
}

/// Build the index now that the policy is written: without it the first
/// calls of the agent would read the whole repository under a budget of a
/// few seconds. A failure here (a directory that is not a Git repository
/// yet) leaves the configuration in place and is only reported.
fn index(root: &Path, depth: Option<u8>) {
    let built = sci_core::Engine::new(root)
        .map_err(AnyError::from)
        .and_then(|engine| {
            crate::index::build(&engine, 1, &|line| println!("sci init: index: {line}"))
        });
    match built {
        Ok(_) if depth == Some(2) => println!(
            "sci init: depth 2 also needs every function encoded once: run `sci index --depth 2` (minutes, and it resumes if interrupted); until then a depth-2 search covers only the functions already encoded"
        ),
        Ok(_) => {}
        Err(error) => eprintln!(
            "sci init: index not built ({error}); run `sci index` once this is a Git repository"
        ),
    }
}

fn parse_args(args: &[OsString]) -> Result<Options, AnyError> {
    let mut client = None;
    let mut hook = false;
    let mut dry_run = false;
    let mut no_index = false;
    let mut depth = None;
    let mut options = args.iter();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--client") => {
                if client.is_some() {
                    return Err("duplicate --client option".into());
                }
                let value = options.next().ok_or("--client requires a value")?;
                client = Some(Client::parse(value).ok_or_else(|| {
                    format!("unknown client {value:?}; expected claude, codex, cursor or opencode")
                })?);
            }
            Some("--hook") => {
                if hook {
                    return Err("duplicate --hook option".into());
                }
                hook = true;
            }
            Some("--dry-run") => {
                if dry_run {
                    return Err("duplicate --dry-run option".into());
                }
                dry_run = true;
            }
            Some("--no-index") => {
                if no_index {
                    return Err("duplicate --no-index option".into());
                }
                no_index = true;
            }
            Some("--depth") => {
                if depth.is_some() {
                    return Err("duplicate --depth option".into());
                }
                let value = options.next().ok_or("--depth requires a value")?;
                depth = Some(match value.to_str() {
                    Some("0") => 0,
                    Some("1") => 1,
                    Some("2") => 2,
                    _ => return Err("--depth must be 0, 1 or 2".into()),
                });
            }
            _ => {
                return Err(format!(
                    "invalid init option {option:?} (usage: sci [--repo-root <path>] init --client claude|codex|cursor|opencode [--depth 0|1|2] [--hook] [--no-index] [--dry-run])"
                )
                .into());
            }
        }
    }
    let client = client.ok_or(
        "usage: sci [--repo-root <path>] init --client claude|codex|cursor|opencode [--depth 0|1|2] [--hook] [--no-index] [--dry-run]",
    )?;
    Ok(Options {
        client,
        hook,
        dry_run,
        no_index,
        depth,
    })
}

fn server_args(explicit_root: Option<&Path>) -> Result<Vec<String>, AnyError> {
    let mut args = Vec::new();
    if let Some(root) = explicit_root {
        let root = root
            .to_str()
            .ok_or("repository root path is not valid UTF-8")?;
        args.push("--repo-root".to_owned());
        args.push(root.to_owned());
    }
    args.push("mcp".to_owned());
    args.push("serve".to_owned());
    Ok(args)
}

fn plan_policy(root: &Path) -> Result<Option<PlannedWrite>, AnyError> {
    let path = root.join(POLICY_FILE);
    match fs::symlink_metadata(&path) {
        Ok(_) => Ok(None),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Some(PlannedWrite {
            label: POLICY_FILE.to_owned(),
            path,
            old: None,
            new: POLICY_TOML.as_bytes().to_vec(),
            mode: None,
            kind: ChangeKind::Create,
        })),
        Err(error) => Err(error.into()),
    }
}

/// The server definition of one client. With `depth`, the server starts with
/// `SCI_DEPTH` set: the default of every call that names no depth.
fn plan_client_config(
    root: &Path,
    client: Client,
    args: &[String],
    depth: Option<u8>,
) -> Result<Option<PlannedWrite>, AnyError> {
    let relative = client.config_path();
    let env = depth.map(|depth| json!({"SCI_DEPTH": depth.to_string()}));
    match client {
        Client::Claude | Client::Cursor => {
            let mut expected = json!({"command": "sci", "args": args});
            if let Some(env) = env {
                expected["env"] = env;
            }
            plan_json_config(root, relative, "mcpServers", expected)
        }
        Client::Opencode => {
            let mut command = Vec::with_capacity(args.len() + 1);
            command.push("sci".to_owned());
            command.extend(args.iter().cloned());
            let mut expected = json!({"type": "local", "command": command, "enabled": true});
            if let Some(env) = env {
                expected["environment"] = env;
            }
            plan_json_config(root, relative, "mcp", expected)
        }
        Client::Codex => plan_codex_config(root, relative, args, depth),
    }
}

fn plan_json_config(
    root: &Path,
    relative: &str,
    section: &str,
    expected: Value,
) -> Result<Option<PlannedWrite>, AnyError> {
    let path = validate_relative_target(root, Path::new(relative))?;
    let old = read_existing_regular(&path, relative)?;
    let mut document = match &old {
        Some(bytes) => {
            let value: Value = serde_json::from_slice(bytes)
                .map_err(|error| format!("cannot parse existing {relative}: {error}"))?;
            if !value.is_object() {
                return Err(format!("existing {relative} is not a JSON object").into());
            }
            value
        }
        None => json!({}),
    };
    let object = document
        .as_object_mut()
        .ok_or_else(|| format!("existing {relative} is not a JSON object"))?;
    if !object.contains_key(section) {
        object.insert(section.to_owned(), Value::Object(Map::new()));
    }
    let group = object
        .get_mut(section)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("existing {relative} has a non-object {section:?} field"))?;
    match group.get("sci") {
        Some(existing) => {
            if existing != &expected {
                return Err(format!(
                    "refusing to overwrite conflicting sci server in {relative} (existing definition differs)"
                )
                .into());
            }
            return Ok(None);
        }
        None => {
            group.insert("sci".to_owned(), expected);
        }
    }
    let mut rendered = serde_json::to_string_pretty(&document)?;
    rendered.push('\n');
    let kind = if old.is_some() {
        ChangeKind::Update
    } else {
        ChangeKind::Create
    };
    Ok(Some(PlannedWrite {
        label: relative.to_owned(),
        path,
        old,
        new: rendered.into_bytes(),
        mode: None,
        kind,
    }))
}

fn plan_codex_config(
    root: &Path,
    relative: &str,
    args: &[String],
    depth: Option<u8>,
) -> Result<Option<PlannedWrite>, AnyError> {
    let path = validate_relative_target(root, Path::new(relative))?;
    let old = read_existing_regular(&path, relative)?;
    let mut table = match &old {
        Some(bytes) => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| format!("existing {relative} is not UTF-8"))?;
            let value: toml::Value = toml::from_str(text)
                .map_err(|error| format!("cannot parse existing {relative}: {error}"))?;
            match value {
                toml::Value::Table(table) => table,
                _ => return Err(format!("existing {relative} is not a TOML table").into()),
            }
        }
        None => toml::Table::new(),
    };
    if !table.contains_key("mcp_servers") {
        table.insert(
            "mcp_servers".to_owned(),
            toml::Value::Table(toml::Table::new()),
        );
    }
    let servers = table
        .get_mut("mcp_servers")
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| format!("existing {relative} has a non-table mcp_servers field"))?;

    let mut sci = toml::Table::new();
    sci.insert("command".to_owned(), toml::Value::String("sci".to_owned()));
    sci.insert(
        "args".to_owned(),
        toml::Value::Array(
            args.iter()
                .map(|arg| toml::Value::String(arg.clone()))
                .collect(),
        ),
    );
    if let Some(depth) = depth {
        let mut env = toml::Table::new();
        env.insert(
            "SCI_DEPTH".to_owned(),
            toml::Value::String(depth.to_string()),
        );
        sci.insert("env".to_owned(), toml::Value::Table(env));
    }
    let expected = toml::Value::Table(sci);

    match servers.get("sci") {
        Some(existing) => {
            if existing != &expected {
                return Err(format!(
                    "refusing to overwrite conflicting sci server in {relative} (existing definition differs)"
                )
                .into());
            }
            return Ok(None);
        }
        None => {
            servers.insert("sci".to_owned(), expected);
        }
    }

    let mut rendered = toml::to_string(&table)?;
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    let kind = if old.is_some() {
        ChangeKind::Update
    } else {
        ChangeKind::Create
    };
    Ok(Some(PlannedWrite {
        label: relative.to_owned(),
        path,
        old,
        new: rendered.into_bytes(),
        mode: None,
        kind,
    }))
}

fn plan_hook(root: &Path, explicit_root: Option<&Path>) -> Result<Option<PlannedWrite>, AnyError> {
    let hook = resolve_hook_path(root)?;
    validate_hook_target(root, &hook)?;
    let label = hook
        .strip_prefix(root)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| hook.display().to_string());
    let script = hook_script(explicit_root)?;
    let new = script.into_bytes();
    let old = read_existing_regular(&hook, &label)?;
    match &old {
        None => Ok(Some(PlannedWrite {
            label,
            path: hook,
            old: None,
            new,
            mode: Some(0o755),
            kind: ChangeKind::Create,
        })),
        Some(bytes) => {
            let has_marker = std::str::from_utf8(bytes)
                .ok()
                .is_some_and(|text| text.lines().any(|line| line == HOOK_MARKER));
            if !has_marker {
                return Err(format!(
                    "refusing to overwrite existing third-party hook {} (missing SCI marker)",
                    hook.display()
                )
                .into());
            }
            if bytes == &new && hook_is_executable(&hook)? {
                return Ok(None);
            }
            Ok(Some(PlannedWrite {
                label,
                path: hook,
                old,
                new,
                mode: Some(0o755),
                kind: ChangeKind::Update,
            }))
        }
    }
}

fn resolve_hook_path(root: &Path) -> Result<PathBuf, AnyError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-path", "hooks/pre-commit"])
        .output()
        .map_err(|error| format!("cannot run git to locate the pre-commit hook: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "cannot install pre-commit hook: {} is not a Git repository ({})",
            root.display(),
            stderr.trim()
        )
        .into());
    }
    let raw = String::from_utf8(output.stdout)
        .map_err(|_| "git returned a non-UTF-8 path for the pre-commit hook")?;
    let raw = raw.trim_end_matches(['\r', '\n']);
    if raw.is_empty() {
        return Err("git returned an empty pre-commit hook path".into());
    }
    let path = Path::new(raw);
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    })
}

fn hook_script(explicit_root: Option<&Path>) -> Result<String, AnyError> {
    let mut script = String::from("#!/bin/sh\n");
    script.push_str(HOOK_MARKER);
    script.push('\n');
    script.push_str("# Managed by `sci init --hook`; remove this file to uninstall.\n");
    script.push_str("set -eu\n");
    match explicit_root {
        Some(root) => {
            let root = root
                .to_str()
                .ok_or("repository root path is not valid UTF-8")?;
            script.push_str(&format!(
                "exec sci --repo-root {} check-staged\n",
                shell_single_quote(root)
            ));
        }
        None => script.push_str("exec sci check-staged\n"),
    }
    Ok(script)
}

fn shell_single_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

fn hook_is_executable(path: &Path) -> Result<bool, AnyError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)?.permissions().mode();
        Ok(mode & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(true)
    }
}

/// Reject symlinks in any existing target or parent component, and require
/// existing final targets to be regular files.
fn validate_relative_target(root: &Path, relative: &Path) -> Result<PathBuf, AnyError> {
    let components: Vec<Component<'_>> = relative.components().collect();
    if components.is_empty() {
        return Err("invalid empty target path".into());
    }
    let mut current = root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(name) = component else {
            return Err(format!("invalid relative target path {}", relative.display()).into());
        };
        current.push(name);
        let final_component = index + 1 == components.len();
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(format!(
                        "refusing to write through symbolic link {}",
                        current.display()
                    )
                    .into());
                }
                if final_component {
                    if !metadata.file_type().is_file() {
                        return Err(format!(
                            "refusing to overwrite non-regular file {}",
                            current.display()
                        )
                        .into());
                    }
                } else if !metadata.is_dir() {
                    return Err(format!("{} is not a directory", current.display()).into());
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(root.join(relative))
}

fn validate_hook_target(root: &Path, hook: &Path) -> Result<(), AnyError> {
    if let Ok(relative) = hook.strip_prefix(root) {
        let components: Vec<Component<'_>> = relative.components().collect();
        let mut current = root.to_path_buf();
        for (index, component) in components.iter().enumerate() {
            let Component::Normal(name) = component else {
                return Err(format!("invalid hook path {}", hook.display()).into());
            };
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(format!(
                            "refusing to write through symbolic link {}",
                            current.display()
                        )
                        .into());
                    }
                    if index + 1 < components.len() {
                        if !metadata.is_dir() {
                            return Err(format!("{} is not a directory", current.display()).into());
                        }
                    } else if !metadata.file_type().is_file() {
                        return Err(format!(
                            "refusing to overwrite non-regular file {}",
                            current.display()
                        )
                        .into());
                    }
                }
                Err(error) if error.kind() == ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            }
        }
        return Ok(());
    }
    if let Some(parent) = hook.parent() {
        match fs::symlink_metadata(parent) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(format!(
                        "refusing to write through symbolic link {}",
                        parent.display()
                    )
                    .into());
                }
                if !metadata.is_dir() {
                    return Err(format!("{} is not a directory", parent.display()).into());
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    match fs::symlink_metadata(hook) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "refusing to overwrite symbolic link hook {}",
                    hook.display()
                )
                .into());
            }
            if !metadata.file_type().is_file() {
                return Err(
                    format!("refusing to overwrite non-regular file {}", hook.display()).into(),
                );
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn read_existing_regular(path: &Path, label: &str) -> Result<Option<Vec<u8>>, AnyError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read existing {label}: {error}").into()),
    }
}

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempGuard {
    path: PathBuf,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Write `bytes` atomically: create a uniquely named temporary file in the
/// target's directory, flush and fsync it, then rename it over the target.
fn atomic_write(path: &Path, bytes: &[u8], mode: Option<u32>) -> Result<(), AnyError> {
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if metadata.file_type().is_symlink() {
            return Err(
                format!("refusing to write through symbolic link {}", path.display()).into(),
            );
        }
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid target path {}", path.display()))?;
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| format!("invalid target file name {}", path.display()))?;

    let (temp_path, mut file) = loop {
        let counter = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{name}.sci-tmp-{}-{counter}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    let guard = TempGuard {
        path: temp_path.clone(),
    };
    file.write_all(bytes)?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        let permissions = fs::Permissions::from_mode(mode);
        fs::set_permissions(&temp_path, permissions)?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp_path, path)?;
    drop(guard);
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

fn print_diff(change: &PlannedWrite) {
    let old_ref = match change.old {
        Some(_) => format!("a/{}", change.label),
        None => "/dev/null".to_owned(),
    };
    println!("--- {old_ref}");
    println!("+++ b/{}", change.label);
    let old_text = change
        .old
        .as_deref()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let new_text = String::from_utf8_lossy(&change.new).into_owned();
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();

    if change.old.is_none() {
        println!("@@ -0,0 +1,{} @@", new_lines.len());
        for line in &new_lines {
            println!("+{line}");
        }
        return;
    }
    if old_text == new_text {
        println!("@@ content unchanged (metadata only) @@");
        return;
    }
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let context_before = prefix.min(3);
    let context_after = suffix.min(3);
    let start_old = prefix - context_before;
    let old_count = context_before + (old_lines.len() - prefix - suffix) + context_after;
    let new_count = context_before + (new_lines.len() - prefix - suffix) + context_after;
    println!(
        "@@ -{},{} +{},{} @@",
        start_old + 1,
        old_count,
        start_old + 1,
        new_count
    );
    for line in &old_lines[start_old..prefix] {
        println!(" {line}");
    }
    for line in &old_lines[prefix..old_lines.len() - suffix] {
        println!("-{line}");
    }
    for line in &new_lines[prefix..new_lines.len() - suffix] {
        println!("+{line}");
    }
    for line in &old_lines[old_lines.len() - suffix..] {
        println!(" {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_single_quote_escapes_quotes_and_spaces() {
        assert_eq!(shell_single_quote("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(shell_single_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn hook_script_contains_marker_and_quoted_root() {
        let script = hook_script(Some(Path::new("/tmp/repo root"))).unwrap();
        assert!(script.lines().any(|line| line == HOOK_MARKER));
        assert!(script.contains("exec sci --repo-root '/tmp/repo root' check-staged"));
        let plain = hook_script(None).unwrap();
        assert!(plain.contains("exec sci check-staged"));
    }

    #[test]
    fn init_args_reject_duplicates_and_unknown_clients() {
        let args =
            |values: &[&str]| -> Vec<OsString> { values.iter().map(OsString::from).collect() };
        assert!(parse_args(&args(&["--client", "claude"])).is_ok());
        assert!(parse_args(&args(&["--client", "unknown"])).is_err());
        assert!(parse_args(&args(&["--client", "claude", "--client", "codex"])).is_err());
        assert!(parse_args(&args(&[])).is_err());
        assert!(parse_args(&args(&["--client", "claude", "--hook", "--hook"])).is_err());
    }

    #[test]
    fn init_depth_is_parsed_and_written_for_every_client() {
        let args =
            |values: &[&str]| -> Vec<OsString> { values.iter().map(OsString::from).collect() };
        let parsed = parse_args(&args(&["--client", "claude", "--depth", "2"])).unwrap();
        assert_eq!(parsed.depth, Some(2));
        assert_eq!(
            parse_args(&args(&["--client", "claude"])).unwrap().depth,
            None
        );
        assert!(parse_args(&args(&["--client", "claude", "--depth", "3"])).is_err());
        assert!(parse_args(&args(&["--client", "claude", "--depth"])).is_err());
        assert!(parse_args(&args(&[
            "--client", "claude", "--depth", "1", "--depth", "2"
        ]))
        .is_err());

        let server = vec!["mcp".to_owned(), "serve".to_owned()];
        let written = |client: Client, depth: Option<u8>| -> String {
            let root = std::env::temp_dir().join(format!(
                "sci-init-depth-{}-{client:?}-{depth:?}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            let change = plan_client_config(&root, client, &server, depth)
                .unwrap()
                .expect("a new configuration");
            let _ = fs::remove_dir_all(&root);
            String::from_utf8(change.new).unwrap()
        };
        for client in [Client::Claude, Client::Cursor] {
            let config: Value = serde_json::from_str(&written(client, Some(2))).unwrap();
            assert_eq!(config["mcpServers"]["sci"]["env"]["SCI_DEPTH"], "2");
            let plain: Value = serde_json::from_str(&written(client, None)).unwrap();
            assert!(plain["mcpServers"]["sci"].get("env").is_none());
        }
        let opencode: Value = serde_json::from_str(&written(Client::Opencode, Some(1))).unwrap();
        assert_eq!(opencode["mcp"]["sci"]["environment"]["SCI_DEPTH"], "1");
        let codex: toml::Value = toml::from_str(&written(Client::Codex, Some(2))).unwrap();
        assert_eq!(
            codex["mcp_servers"]["sci"]["env"]["SCI_DEPTH"].as_str(),
            Some("2")
        );
        assert!(!written(Client::Codex, None).contains("SCI_DEPTH"));
    }
}
