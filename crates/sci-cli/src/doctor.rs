//! `sci doctor --json` and `sci check-staged`: installation diagnostics and
//! the staged-change gate.

use crate::AnyError;
use sci_core::{DoctorInfo, Engine, Response, Tool, SUPPORTED_MCP_REVISIONS};
use serde_json::json;
use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct SelfTest {
    ok: bool,
    elapsed_ms: u64,
    error: Option<String>,
}

/// Print [`sci_core::DoctorInfo`] as one JSON line, extended with protocol
/// revisions, a temporary-repository self-test and non-fatal warnings. Exit 0
/// when deterministic analysis and the self-test are ready, 1 otherwise.
pub fn run(engine: &Engine, args: &[OsString]) -> Result<u8, AnyError> {
    if !matches!(args, [json] if json == "--json") {
        return Err("usage: sci doctor --json".into());
    }
    let info: DoctorInfo = engine.doctor_info();
    let self_test = run_self_test();

    let mut warnings: Vec<String> = Vec::new();
    if !info.z3_available {
        warnings.push("z3 is not available; formal proof checks will be skipped".to_owned());
    }
    if !info.ml_compiled {
        warnings.push("ML support is not compiled into this build".to_owned());
    } else if info.ml_status != "available" {
        warnings.push(format!(
            "ML support is compiled but unavailable: {}",
            info.ml_status
        ));
    }
    if info.git_head.is_none() {
        warnings.push("Git HEAD is unavailable".to_owned());
    }
    if !info.local_policy_loaded {
        warnings.push("No local repository policy (.sci-gate.toml) is loaded".to_owned());
    }
    if !self_test.ok {
        warnings.push(match self_test.error.as_deref() {
            Some(error) => format!("Deterministic self-test failed: {error}"),
            None => "Deterministic self-test failed".to_owned(),
        });
    }

    let mut value = serde_json::to_value(&info)?;
    let object = value
        .as_object_mut()
        .ok_or("doctor diagnostics must serialize as a JSON object")?;
    object.insert("mcp_revisions".into(), json!(SUPPORTED_MCP_REVISIONS));
    object.insert(
        "self_test".into(),
        json!({
            "ok": self_test.ok,
            "elapsed_ms": self_test.elapsed_ms,
            "error": self_test.error,
        }),
    );
    object.insert("warnings".into(), json!(warnings));

    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &value)?;
    writeln!(stdout)?;
    stdout.flush()?;

    let ready = info.deterministic_ready && self_test.ok;
    Ok(u8::from(!ready))
}

/// Run a minimal deterministic round-trip on a fresh temporary Git repository
/// containing one tiny Python module.
fn run_self_test() -> SelfTest {
    let started = Instant::now();
    let error = self_test_round_trip().err();
    let elapsed = started.elapsed().as_millis();
    let elapsed_ms = u64::try_from(elapsed).unwrap_or(u64::MAX);
    SelfTest {
        ok: error.is_none(),
        elapsed_ms,
        error,
    }
}

fn self_test_round_trip() -> Result<(), String> {
    let repo = TempRepo::create()?;
    let root = repo.path();
    let output = Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("cannot run git init: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git init failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    fs::write(
        root.join("sample.py"),
        "def add(left, right):\n    total = left + right\n    return total\n\n",
    )
    .map_err(|error| format!("cannot write self-test source: {error}"))?;
    let engine = Engine::new(root).map_err(|error| error.to_string())?;
    let response = engine
        .execute(Tool::GetAnalysisCoverage, json!({"repo": "app"}))
        .map_err(|error| error.to_string())?;
    if response.json["schema_version"] != json!("1.0")
        || response.json["tool"] != json!("get_analysis_coverage")
    {
        return Err("unexpected self-test response envelope".to_owned());
    }
    Ok(())
}

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// A uniquely named temporary directory inside `std::env::temp_dir()` that is
/// always removed, including on early errors.
struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn create() -> Result<Self, String> {
        let base = std::env::temp_dir();
        for _ in 0..64 {
            let counter = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = base.join(format!(
                "sci-doctor-selftest-{}-{}-{}",
                std::process::id(),
                nanos,
                counter
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!("cannot create self-test directory: {error}"));
                }
            }
        }
        Err("cannot allocate a unique self-test directory".to_owned())
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Gate the Git index against `HEAD` (unstaged edits are ignored). Print one
/// JSON line. Exit 0 when the response is not blocking, 1 when it is blocking,
/// and 2 on any technical error.
pub fn check_staged(engine: &Engine, args: &[OsString]) -> Result<u8, AnyError> {
    let timeout_ms = parse_check_staged_args(args)?;
    let input = match timeout_ms {
        Some(timeout_ms) => json!({"timeout_ms": timeout_ms}),
        None => json!({}),
    };
    let response = engine.check_staged(input)?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &response.json)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(staged_exit_code(Ok(response)))
}

fn parse_check_staged_args(args: &[OsString]) -> Result<Option<u64>, AnyError> {
    let mut timeout_ms = None;
    let mut options = args.iter();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--timeout-ms") => {
                if timeout_ms.is_some() {
                    return Err("duplicate --timeout-ms option".into());
                }
                let value = options
                    .next()
                    .ok_or("--timeout-ms requires a positive integer")?;
                let text = value
                    .to_str()
                    .ok_or("--timeout-ms value is not valid UTF-8")?;
                if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(format!(
                        "invalid --timeout-ms value {text:?}: expected a positive integer"
                    )
                    .into());
                }
                let parsed: u64 = text.parse().map_err(|_| {
                    format!("invalid --timeout-ms value {text:?}: expected a positive integer")
                })?;
                if parsed == 0 {
                    return Err("invalid --timeout-ms value 0: expected a positive integer".into());
                }
                timeout_ms = Some(parsed);
            }
            _ => {
                return Err(format!(
                    "invalid check-staged option {option:?} (usage: sci [--repo-root <path>] check-staged [--timeout-ms <n>])"
                )
                .into());
            }
        }
    }
    Ok(timeout_ms)
}

fn staged_exit_code(result: std::result::Result<Response, sci_core::Error>) -> u8 {
    match result {
        Ok(response) => u8::from(response.blocking),
        Err(_) => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn check_staged_exit_code_maps_blocking_and_error() {
        assert_eq!(
            staged_exit_code(Ok(Response {
                json: json!({}),
                blocking: false,
            })),
            0
        );
        assert_eq!(
            staged_exit_code(Ok(Response {
                json: json!({}),
                blocking: true,
            })),
            1
        );
        let engine = Engine::new(std::env::temp_dir()).expect("temp dir engine");
        let error = match engine.check_staged(json!([])) {
            Ok(_) => panic!("non-object check_staged input must fail"),
            Err(error) => error,
        };
        assert_eq!(staged_exit_code(Err(error)), 2);
    }

    #[test]
    fn check_staged_args_parse_timeout_and_reject_invalid() {
        let args =
            |values: &[&str]| -> Vec<OsString> { values.iter().map(OsString::from).collect() };
        assert_eq!(parse_check_staged_args(&args(&[])).unwrap(), None);
        assert_eq!(
            parse_check_staged_args(&args(&["--timeout-ms", "1500"])).unwrap(),
            Some(1500)
        );
        for invalid in [
            &["--timeout-ms"][..],
            &["--timeout-ms", "0"],
            &["--timeout-ms", "abc"],
            &["--timeout-ms", "-5"],
            &["--timeout-ms", "10", "--timeout-ms", "20"],
            &["--unknown"],
        ] {
            assert!(
                parse_check_staged_args(&args(invalid)).is_err(),
                "expected {invalid:?} to be rejected"
            );
        }
    }
}
