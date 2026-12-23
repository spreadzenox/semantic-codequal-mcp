//! `Engine::doctor_info`: cheap, bounded, secret-free installation checks.

use crate::policy::{Policy, POLICY_FILE};
use crate::{DoctorInfo, GRAMMARS, ML_FEATURE_ENABLED};
use std::fs;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Budget of one diagnostic child process (`git`, `z3 --version`).
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// Largest child output or policy file the doctor reads.
const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_VERSION_CHARS: usize = 200;

pub(crate) fn info(root: &Path) -> DoctorInfo {
    let git_dir = git_dir(root);
    let git_available = git_dir.is_some();
    let git_head = git_dir.as_ref().and_then(|_| head(root));
    let cache = git_dir
        .as_deref()
        .unwrap_or(&root.join(".git"))
        .join("sci-v1");
    let cache_writable = git_dir
        .as_deref()
        .is_some_and(|git_dir| cache_writable(&cache, git_dir));
    let base_policy = match (&git_dir, &git_head) {
        (Some(_), Some(_)) => git(root, &["cat-file", "blob", &format!("HEAD:{POLICY_FILE}")]),
        // Unborn branch: the repository file is the only candidate base.
        (Some(_), None) => worktree_policy(root),
        (None, _) => None,
    };
    let local_policy = worktree_policy(root);
    let parses = |bytes: Option<Vec<u8>>| bytes.is_some_and(|b| Policy::load(Some(&b)).is_ok());
    let catalog_v3_digest = sci_cost::v3::load_embedded()
        .map(|catalog| catalog.sha256())
        .unwrap_or_default();
    let laws_digest = sci_norm::LawSet::embedded()
        .map(|laws| laws.digest_hex())
        .unwrap_or_default();
    let grammars: Vec<String> = GRAMMARS.map(str::to_owned).to_vec();
    let z3 = sci_verify::solver::resolve_z3_binary();
    let z3_version = z3.as_deref().and_then(z3_version);
    DoctorInfo {
        repo_root: root.display().to_string(),
        git_available,
        git_head,
        cache_path: cache.display().to_string(),
        cache_writable,
        base_policy_loaded: parses(base_policy),
        local_policy_loaded: parses(local_policy),
        deterministic_ready: git_available
            && cache_writable
            && !catalog_v3_digest.is_empty()
            && !laws_digest.is_empty()
            && !grammars.is_empty(),
        catalog_v3_digest,
        laws_digest,
        grammars,
        z3_available: z3.is_some(),
        z3_version,
        ml_compiled: ML_FEATURE_ENABLED,
        ml_status: ml_status(),
    }
}

/// The canonical Git directory when `root` is the top level of a working Git
/// repository (`.git` may be a directory or, for linked worktrees and
/// submodules, a `gitdir:` file).
fn git_dir(root: &Path) -> Option<PathBuf> {
    fs::symlink_metadata(root.join(".git")).ok()?;
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    let top = Path::new(std::str::from_utf8(&top).ok()?.trim_end_matches('\n'))
        .canonicalize()
        .ok()?;
    if top != root {
        return None;
    }
    let dir = git(root, &["rev-parse", "--absolute-git-dir"])?;
    let dir = Path::new(std::str::from_utf8(&dir).ok()?.trim_end_matches('\n'))
        .canonicalize()
        .ok()?;
    dir.is_dir().then_some(dir)
}

/// The `HEAD` commit, `None` on an unborn branch or any Git error.
fn head(root: &Path) -> Option<String> {
    let bytes = git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
    let sha = std::str::from_utf8(&bytes).ok()?.trim();
    (matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| sha.to_owned())
}

/// Probe the cache directory (or the Git directory that will hold it) by
/// creating and removing one uniquely named file. Never follows a symlinked
/// cache directory, which the analysis also refuses.
fn cache_writable(cache: &Path, git_dir: &Path) -> bool {
    let directory = match fs::symlink_metadata(cache) {
        Ok(meta) if meta.is_dir() => cache,
        Ok(_) => return false,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => git_dir,
        Err(_) => return false,
    };
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let probe = directory.join(format!(
        ".sci-doctor-probe-{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let created = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    let removed = created && fs::remove_file(&probe).is_ok();
    created && removed
}

/// The working-tree `.sci-gate.toml`, if it is a regular file of bounded size.
fn worktree_policy(root: &Path) -> Option<Vec<u8>> {
    let path = root.join(POLICY_FILE);
    if !fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_READ_BYTES).then_some(bytes)
}

fn z3_version(binary: &Path) -> Option<String> {
    let mut command = Command::new(binary);
    command.arg("--version");
    let output = bounded(command)?;
    let text = String::from_utf8_lossy(&output);
    let line = strip_ansi(text.lines().find(|line| !line.trim().is_empty())?);
    let line: String = line.trim().chars().take(MAX_VERSION_CHARS).collect();
    (!line.is_empty()).then_some(line)
}

/// Remove ANSI escape sequences and every other control character.
fn strip_ansi(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() {
            output.push(c);
        }
    }
    output
}

/// The ML status, with the configured model directory never echoed back.
fn ml_status() -> String {
    let ml = crate::ml::status_from_env();
    if ml.ml_available {
        return "available".to_owned();
    }
    let mut reason = ml.reason.unwrap_or_else(|| "unavailable".to_owned());
    if let Some(dir) = crate::ml::model_dir_from_env() {
        let dir = dir.to_string_lossy();
        if !dir.is_empty() {
            reason = reason.replace(dir.as_ref(), "$SCI_MODEL_DIR");
        }
    }
    strip_ansi(&reason)
}

/// Run a read-only Git query in `root`, with the same isolation as analysis.
fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args([
            "--no-replace-objects",
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    bounded(command)
}

/// Run `command` with null stdin/stderr and its stdout in an anonymous
/// temporary file; kill its process group past [`PROBE_TIMEOUT`]. `None` on
/// spawn failure, non-zero exit, timeout or oversized output.
fn bounded(mut command: Command) -> Option<Vec<u8>> {
    let mut output = tempfile::tempfile().ok()?;
    command
        .stdin(Stdio::null())
        .stdout(output.try_clone().ok()?)
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().ok()?;
    let end = Instant::now() + PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    output.rewind().ok()?;
    let mut bytes = Vec::new();
    output
        .take(MAX_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_READ_BYTES).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::strip_ansi;

    #[test]
    fn version_lines_are_cleaned() {
        assert_eq!(
            strip_ansi("\u{1b}[1mZ3 version 4.13.4 - 64 bit\u{1b}[0m\r"),
            "Z3 version 4.13.4 - 64 bit"
        );
    }
}
